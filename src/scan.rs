//! TeX project scanning: inputs, figures, bibliographies, and local styles.
//!
//! Command detection ignores material after an unescaped `%`. Full-line comments
//! are dropped later. Trailing comments on a code line are left in the output,
//! matching the original tool, so `verbatim` / `\verb` contents are not rewritten.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::Error;

const MAX_TEXT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_INPUT_DEPTH: usize = 100;

/// A figure that will be copied into the bundle and referenced as `figN.pdf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FigurePlan {
    pub src_rel: String,
    /// Name used when the file is first copied (`fig1.eps`, `fig2.pdf`, ...).
    pub staged_name: String,
    /// Name referenced from the flattened TeX and kept in the bundle.
    pub output_name: String,
}

#[derive(Debug)]
struct GraphicsHit {
    start: usize,
    end: usize,
    src_rel: String,
    ext: String,
}

pub(crate) fn find_main_file(dir: &Path) -> Result<String, Error> {
    // Source order of the original set literal was Main.tex, then main.tex.
    for name in ["Main.tex", "main.tex"] {
        let path = dir.join(name);
        if path.is_file() {
            return Ok(name.to_string());
        }
    }
    Err(Error::MainFileNotFound {
        dir: dir.to_path_buf(),
    })
}

pub(crate) fn read_text_lines(path: &Path) -> Result<Vec<String>, Error> {
    let meta = fs::metadata(path).map_err(|err| Error::io(path, err))?;
    if !meta.is_file() {
        return Err(Error::NotAFile {
            path: path.display().to_string(),
        });
    }
    if meta.len() > MAX_TEXT_BYTES {
        return Err(Error::Usage {
            message: format!(
                "refusing to read {} ({} bytes exceeds the {MAX_TEXT_BYTES} byte text limit)",
                path.display(),
                meta.len()
            ),
        });
    }
    let bytes = fs::read(path).map_err(|err| Error::io(path, err))?;
    let text = decode_bytes(&bytes);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.is_empty() {
        return Ok(Vec::new());
    }
    Ok(text.split_inclusive('\n').map(str::to_string).collect())
}

fn decode_bytes(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec())
        .unwrap_or_else(|_| bytes.iter().map(|byte| *byte as char).collect())
}

/// Lexical project-relative path. Rejects absolute paths and `..`.
pub(crate) fn normalize_rel(rel: &str) -> Result<String, Error> {
    if rel.is_empty() || rel.contains('\0') || rel.contains('\\') {
        return Err(Error::PathEscape {
            relative: rel.to_string(),
        });
    }
    let path = Path::new(rel);
    if path.is_absolute() {
        return Err(Error::PathEscape {
            relative: rel.to_string(),
        });
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                if part.is_empty() || part.contains('\0') || part == "." || part == ".." {
                    return Err(Error::PathEscape {
                        relative: rel.to_string(),
                    });
                }
                parts.push(part.into_owned());
            }
            Component::CurDir => {}
            _ => {
                return Err(Error::PathEscape {
                    relative: rel.to_string(),
                });
            }
        }
    }
    if parts.is_empty() {
        return Err(Error::PathEscape {
            relative: rel.to_string(),
        });
    }
    Ok(parts.join("/"))
}

pub(crate) fn resolve_inside(root_canon: &Path, rel: &str) -> Result<PathBuf, Error> {
    let norm = normalize_rel(rel)?;
    let joined = root_canon.join(&norm);
    if !joined.exists() {
        return Err(Error::MissingFile { path: norm });
    }
    let canon = joined
        .canonicalize()
        .map_err(|err| Error::io(&joined, err))?;
    if !canon.starts_with(root_canon) || canon == root_canon {
        return Err(Error::PathEscape { relative: norm });
    }
    if !canon.is_file() {
        return Err(Error::NotAFile { path: norm });
    }
    Ok(canon)
}

pub(crate) fn expand_inputs(root_canon: &Path, main_rel: &str) -> Result<Vec<String>, Error> {
    let mut stack = Vec::new();
    expand_one(root_canon, main_rel, &mut stack)
}

fn expand_one(root_canon: &Path, rel: &str, stack: &mut Vec<String>) -> Result<Vec<String>, Error> {
    let rel = normalize_rel(rel)?;
    if stack.iter().any(|seen| seen == &rel) || stack.len() >= MAX_INPUT_DEPTH {
        return Err(Error::Cycle { file: rel });
    }
    let path = resolve_inside(root_canon, &rel)?;
    stack.push(rel);
    let mut lines = read_text_lines(&path)?;
    let mut index = 0;
    while index < lines.len() {
        if let Some(child) = input_target(&lines[index])? {
            let mut block = expand_one(root_canon, &child, stack)?;
            if let Some(last) = block.last_mut() {
                if !last.ends_with('\n') {
                    last.push('\n');
                }
            }
            let mut merged = Vec::with_capacity(lines.len() + block.len());
            merged.extend(lines[..index].iter().cloned());
            merged.extend(block);
            merged.extend(lines[index + 1..].iter().cloned());
            lines = merged;
            continue;
        }
        index += 1;
    }
    stack.pop();
    Ok(lines)
}

pub(crate) fn remove_full_line_comments(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .filter(|line| !is_full_line_comment(line))
        .collect()
}

pub(crate) fn rewrite_graphics(lines: &mut [String]) -> Result<Vec<FigurePlan>, Error> {
    let mut plans = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for line in lines.iter_mut() {
        let mut cursor = 0;
        loop {
            let Some(hit) = find_graphics_from(line, cursor)? else {
                break;
            };
            let plan_index = if let Some(&existing) = seen.get(&hit.src_rel) {
                existing
            } else {
                let number = plans.len() + 1;
                let staged_name = if hit.ext.eq_ignore_ascii_case("pdf") {
                    format!("fig{number}.pdf")
                } else {
                    format!("fig{number}.eps")
                };
                let output_name = format!("fig{number}.pdf");
                plans.push(FigurePlan {
                    src_rel: hit.src_rel.clone(),
                    staged_name,
                    output_name,
                });
                let index = plans.len() - 1;
                seen.insert(hit.src_rel.clone(), index);
                index
            };
            let replacement = plans[plan_index].output_name.clone();
            let mut updated = String::with_capacity(line.len() + replacement.len());
            updated.push_str(&line[..hit.start]);
            updated.push_str(&replacement);
            updated.push_str(&line[hit.end..]);
            cursor = hit.start + replacement.len();
            *line = updated;
            if !line.is_char_boundary(cursor) {
                return Err(Error::Usage {
                    message: "internal error: figure replacement split a character".into(),
                });
            }
        }
    }
    Ok(plans)
}

pub(crate) fn collect_bibliographies(lines: &[String]) -> Result<Vec<String>, Error> {
    let mut found = Vec::new();
    for line in lines {
        for bib in bibliography_targets(line)? {
            if !found.contains(&bib) {
                found.push(bib);
            }
        }
    }
    Ok(found)
}

pub(crate) fn collect_local_styles(
    root_canon: &Path,
    lines: &[String],
) -> Result<Vec<String>, Error> {
    let mut found = Vec::new();
    for line in lines {
        for sty in style_targets(root_canon, line)? {
            if !found.contains(&sty) {
                found.push(sty);
            }
        }
    }
    Ok(found)
}

pub(crate) fn comment_hyperref(lines: &mut [String]) {
    for line in lines.iter_mut() {
        let newline = line.ends_with('\n');
        let raw = line.trim_end_matches(['\n', '\r']);
        let code = &raw[..comment_cut(raw)];
        let trimmed = code.trim();
        if is_sole_hyperref_usepackage(trimmed) {
            let mut commented = format!("% {trimmed}");
            if newline {
                commented.push('\n');
            }
            *line = commented;
        }
    }
}

pub(crate) fn insert_bbl(lines: &[String], bbl: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        if bibliography_targets(line)
            .ok()
            .map(|items| !items.is_empty())
            .unwrap_or(false)
        {
            out.push("% Added from bbl:\n".to_string());
            out.extend(bbl.iter().cloned());
            if bbl.last().is_some_and(|last| !last.ends_with('\n')) {
                if let Some(last) = out.last_mut() {
                    last.push('\n');
                }
            }
        } else {
            out.push(line.clone());
        }
    }
    out
}

fn input_target(line: &str) -> Result<Option<String>, Error> {
    let raw = line.trim_end_matches(['\n', '\r']);
    let code = &raw[..comment_cut(raw)];
    let trimmed = code.trim();
    let Some(rest) = strip_command(trimmed, &["\\input", "\\include"]) else {
        return Ok(None);
    };
    let Some(rest) = rest.trim_start().strip_prefix('{') else {
        return Ok(None);
    };
    let Some((inside, after)) = take_braced_inside(rest) else {
        return Ok(None);
    };
    if !after.trim().is_empty() {
        return Ok(None);
    }
    let inside = inside.trim();
    if inside.is_empty() {
        return Ok(None);
    }
    let with_ext = ensure_suffix(inside, ".tex");
    Ok(Some(normalize_rel(&with_ext)?))
}

fn find_graphics_from(line: &str, from: usize) -> Result<Option<GraphicsHit>, Error> {
    if from > line.len() || !line.is_char_boundary(from) {
        return Ok(None);
    }
    let raw_end = line.trim_end_matches(['\n', '\r']).len();
    let code_end = comment_cut(&line[..raw_end]);
    if from >= code_end {
        return Ok(None);
    }
    let code = &line[..code_end];
    let needle = "\\includegraphics";
    let Some(rel_at) = code[from..].find(needle) else {
        return Ok(None);
    };
    let cmd_at = from + rel_at;
    let mut index = cmd_at + needle.len();
    index = skip_ws(code, index);
    if code[index..].starts_with('[') {
        let Some(after_opts) = skip_brackets(code, index) else {
            return Ok(None);
        };
        index = skip_ws(code, after_opts);
    }
    if !code[index..].starts_with('{') {
        return Ok(None);
    }
    let Some(close) = skip_braces(code, index) else {
        return Ok(None);
    };
    let filename = code[index + 1..close - 1].trim();
    if filename.is_empty() {
        return Ok(None);
    }
    let src_rel = normalize_rel(filename)?;
    let ext = figure_ext(&src_rel)?;
    Ok(Some(GraphicsHit {
        start: index + 1,
        end: close - 1,
        src_rel,
        ext,
    }))
}

fn bibliography_targets(line: &str) -> Result<Vec<String>, Error> {
    let mut found = Vec::new();
    let raw_end = line.trim_end_matches(['\n', '\r']).len();
    let code_end = comment_cut(&line[..raw_end]);
    let code = &line[..code_end];
    let needle = "\\bibliography";
    let mut from = 0;
    while let Some(rel_at) = code[from..].find(needle) {
        let cmd_at = from + rel_at;
        let index = skip_ws(code, cmd_at + needle.len());
        if !code[index..].starts_with('{') {
            from = cmd_at + needle.len();
            continue;
        }
        let Some(close) = skip_braces(code, index) else {
            break;
        };
        let inside = code[index + 1..close - 1].trim();
        if !inside.is_empty() {
            for part in inside.split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let with_ext = ensure_suffix(part, ".bib");
                let norm = normalize_rel(&with_ext)?;
                if !found.contains(&norm) {
                    found.push(norm);
                }
            }
        }
        from = close;
    }
    Ok(found)
}

fn style_targets(root_canon: &Path, line: &str) -> Result<Vec<String>, Error> {
    let mut found = Vec::new();
    for name in package_names(line)? {
        let with_ext = ensure_suffix(&name, ".sty");
        let rel = normalize_rel(&with_ext)?;
        match resolve_inside(root_canon, &rel) {
            Ok(_) => {
                if !found.contains(&rel) {
                    found.push(rel);
                }
            }
            Err(Error::MissingFile { .. }) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(found)
}

fn package_names(line: &str) -> Result<Vec<String>, Error> {
    let mut names = Vec::new();
    let raw_end = line.trim_end_matches(['\n', '\r']).len();
    let code_end = comment_cut(&line[..raw_end]);
    let code = &line[..code_end];
    let needle = "\\usepackage";
    let mut from = 0;
    while let Some(rel_at) = code[from..].find(needle) {
        let cmd_at = from + rel_at;
        let mut index = skip_ws(code, cmd_at + needle.len());
        if code[index..].starts_with('[') {
            let Some(after_opts) = skip_brackets(code, index) else {
                break;
            };
            index = skip_ws(code, after_opts);
        }
        if !code[index..].starts_with('{') {
            from = cmd_at + needle.len();
            continue;
        }
        let Some(close) = skip_braces(code, index) else {
            break;
        };
        let inside = code[index + 1..close - 1].trim();
        for part in inside.split(',') {
            let part = part.trim();
            if !part.is_empty() {
                names.push(part.to_string());
            }
        }
        from = close;
    }
    Ok(names)
}

fn is_sole_hyperref_usepackage(trimmed: &str) -> bool {
    let Some(rest) = strip_command(trimmed, &["\\usepackage"]) else {
        return false;
    };
    let mut rest = rest.trim_start();
    if rest.starts_with('[') {
        let Some(after) = skip_brackets(rest, 0) else {
            return false;
        };
        rest = rest[after..].trim_start();
    }
    let Some(rest) = rest.strip_prefix('{') else {
        return false;
    };
    let Some((inside, after)) = take_braced_inside(rest) else {
        return false;
    };
    if !after.trim().is_empty() {
        return false;
    }
    let names: Vec<&str> = inside
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    names.len() == 1 && names[0] == "hyperref"
}

fn strip_command<'a>(trimmed: &'a str, commands: &[&str]) -> Option<&'a str> {
    for command in commands {
        if let Some(rest) = trimmed.strip_prefix(command) {
            let boundary_ok =
                rest.is_empty() || rest.starts_with(|c: char| !c.is_ascii_alphanumeric());
            if boundary_ok {
                return Some(rest);
            }
        }
    }
    None
}

fn ensure_suffix(name: &str, suffix: &str) -> String {
    if name.len() >= suffix.len() && &name[name.len() - suffix.len()..] == suffix {
        name.to_string()
    } else {
        format!("{name}{suffix}")
    }
}

fn figure_ext(rel: &str) -> Result<String, Error> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => {
            let lower = ext.to_ascii_lowercase();
            if lower == "pdf" || lower == "eps" {
                Ok(ext.to_string())
            } else {
                Err(Error::UnsupportedFigure {
                    path: rel.to_string(),
                })
            }
        }
        _ => Err(Error::UnsupportedFigure {
            path: rel.to_string(),
        }),
    }
}

fn is_full_line_comment(line: &str) -> bool {
    let raw = line.trim_end_matches(['\n', '\r']);
    if raw.trim().is_empty() {
        return false;
    }
    let code = &raw[..comment_cut(raw)];
    code.trim().is_empty()
}

fn comment_cut(text: &str) -> usize {
    let mut chars = text.char_indices();
    while let Some((index, ch)) = chars.next() {
        if ch == '\\' {
            let _ = chars.next();
            continue;
        }
        if ch == '%' {
            return index;
        }
    }
    text.len()
}

fn skip_ws(text: &str, index: usize) -> usize {
    for (offset, ch) in text[index..].char_indices() {
        if !ch.is_whitespace() {
            return index + offset;
        }
    }
    text.len()
}

fn skip_brackets(text: &str, start: usize) -> Option<usize> {
    if !text[start..].starts_with('[') {
        return None;
    }
    let mut brackets = 0;
    let mut braces = 0;
    for (offset, ch) in text[start..].char_indices() {
        match ch {
            '[' if braces == 0 => brackets += 1,
            ']' if braces == 0 => {
                brackets -= 1;
                if brackets == 0 {
                    return Some(start + offset + 1);
                }
            }
            '{' => braces += 1,
            '}' if braces > 0 => braces -= 1,
            _ => {}
        }
    }
    None
}

fn skip_braces(text: &str, start: usize) -> Option<usize> {
    if !text[start..].starts_with('{') {
        return None;
    }
    let mut depth = 0;
    for (offset, ch) in text[start..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// `text` is the inside of a `{...}` that has already had the opening brace removed,
/// and still contains the closing brace.
fn take_braced_inside(text: &str) -> Option<(&str, &str)> {
    let mut depth = 1;
    for (offset, ch) in text.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[..offset], &text[offset + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "arxiv-scan-{label}-{}-{n}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn prefers_capital_main_when_both_exist() {
        let dir = temp_dir("main");
        fs::write(dir.join("main.tex"), "a\n").unwrap();
        fs::write(dir.join("Main.tex"), "b\n").unwrap();
        assert_eq!(find_main_file(&dir).unwrap(), "Main.tex");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_rejects_parent_and_absolute() {
        assert!(normalize_rel("../secret.tex").is_err());
        assert!(normalize_rel("/etc/passwd").is_err());
        assert!(normalize_rel("sections/../secret.tex").is_err());
        assert_eq!(normalize_rel("./sections/a.tex").unwrap(), "sections/a.tex");
    }

    #[test]
    fn drops_full_line_comments_and_keeps_escaped_percent() {
        let lines = vec![
            "Keep this. % trailing\n".to_string(),
            "% gone\n".to_string(),
            "\\% still here\n".to_string(),
            "\n".to_string(),
        ];
        let kept = remove_full_line_comments(lines);
        assert_eq!(kept.len(), 3);
        assert!(kept[0].contains("% trailing"));
        assert!(kept[1].contains("still here"));
    }

    #[test]
    fn expand_inlines_and_rejects_cycles() {
        let dir = temp_dir("expand");
        fs::write(dir.join("main.tex"), "\\input{section}\nTail.\n").unwrap();
        fs::write(dir.join("section.tex"), "Body.\n").unwrap();
        let root = dir.canonicalize().unwrap();
        let lines = expand_inputs(&root, "main.tex").unwrap();
        let text = lines.concat();
        assert!(text.contains("Body."));
        assert!(text.contains("Tail."));
        assert!(!text.contains("\\input{"));

        fs::write(dir.join("a.tex"), "\\input{b.tex}\n").unwrap();
        fs::write(dir.join("b.tex"), "\\input{a.tex}\n").unwrap();
        let err = expand_inputs(&root, "a.tex").unwrap_err();
        assert!(err.to_string().contains("cyclic"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn graphics_are_flattened_and_deduped() {
        let mut lines = vec![
            "\\includegraphics[width=0.5]{figures/plot.eps}\n".to_string(),
            "See \\includegraphics{figures/plot.eps} again.\n".to_string(),
            "% \\includegraphics{hidden.eps}\n".to_string(),
        ];
        let plans = rewrite_graphics(&mut lines).unwrap();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].src_rel, "figures/plot.eps");
        assert_eq!(plans[0].staged_name, "fig1.eps");
        assert_eq!(plans[0].output_name, "fig1.pdf");
        assert!(lines[0].contains("{fig1.pdf}"));
        assert!(lines[1].contains("{fig1.pdf}"));
        assert!(lines[2].contains("hidden.eps"));
    }

    #[test]
    fn comments_hyperref_with_options_only() {
        let mut lines = vec![
            "\\usepackage{hyperref}\n".to_string(),
            "\\usepackage[colorlinks]{hyperref}\n".to_string(),
            "\\usepackage{amsmath,hyperref}\n".to_string(),
            "\\usepackage{amsmath}\n".to_string(),
        ];
        comment_hyperref(&mut lines);
        assert!(lines[0].starts_with("% "));
        assert!(lines[1].starts_with("% "));
        assert!(lines[2].starts_with("\\usepackage{amsmath,hyperref}"));
        assert!(lines[3].starts_with("\\usepackage{amsmath}"));
    }

    #[test]
    fn bibliography_splits_commas_and_adds_suffix() {
        let lines = vec!["\\bibliography{references,other}\n".to_string()];
        let bibs = collect_bibliographies(&lines).unwrap();
        assert_eq!(bibs, vec!["references.bib", "other.bib"]);
    }

    #[test]
    fn local_style_requires_a_real_file() {
        let dir = temp_dir("sty");
        fs::write(dir.join("custom.sty"), "\\ProvidesPackage{custom}\n").unwrap();
        let root = dir.canonicalize().unwrap();
        let lines = vec!["\\usepackage{custom}\\usepackage{hyperref}\n".to_string()];
        let styles = collect_local_styles(&root, &lines).unwrap();
        assert_eq!(styles, vec!["custom.sty"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn symlink_escape_is_rejected() {
        let dir = temp_dir("symlink");
        let outside = dir.join("outside.eps");
        fs::write(&outside, b"secret").unwrap();
        let project = dir.join("paper");
        fs::create_dir(&project).unwrap();
        std::os::unix::fs::symlink(&outside, project.join("fig.eps")).unwrap();
        let root = project.canonicalize().unwrap();
        let err = resolve_inside(&root, "fig.eps").unwrap_err();
        assert!(err.to_string().contains("outside the project"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }
}
