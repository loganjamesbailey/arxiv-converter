//! End-to-end packaging tests with a stand-in TeX toolchain.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use arxiv_converter::{convert, Error, Options, Toolchain};

struct FakeTools {
    calls: Mutex<Vec<String>>,
    fail_pdflatex: bool,
}

impl FakeTools {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            fail_pdflatex: false,
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls lock").clone()
    }
}

impl Toolchain for FakeTools {
    fn run(&self, program: &str, args: &[String], cwd: &Path) -> Result<(), Error> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(format!("{program} {}", args.join(" ")));
        match program {
            "epstopdf" => {
                let outfile = args
                    .iter()
                    .find_map(|arg| arg.strip_prefix("--outfile="))
                    .ok_or_else(|| Error::Usage {
                        message: "epstopdf missing --outfile".into(),
                    })?;
                fs::write(cwd.join(outfile), b"%PDF-1.4\n%fake figure\n")?;
                Ok(())
            }
            "pdflatex" => {
                if self.fail_pdflatex {
                    return Err(Error::ToolFailed {
                        tool: "pdflatex".into(),
                        detail: "halted".into(),
                    });
                }
                let tex = args.last().ok_or_else(|| Error::Usage {
                    message: "pdflatex missing file".into(),
                })?;
                if !cwd.join(tex).is_file() {
                    return Err(Error::MissingFile { path: tex.clone() });
                }
                let stem = tex.trim_end_matches(".tex");
                fs::write(cwd.join(format!("{stem}.aux")), b"\\bibdata{references}\n")?;
                fs::write(cwd.join(format!("{stem}.log")), b"log\n")?;
                fs::write(cwd.join(format!("{stem}.pdf")), b"%PDF-1.4\n")?;
                if !args.iter().any(|arg| arg == "-no-shell-escape") {
                    return Err(Error::Usage {
                        message: "pdflatex was invoked with shell escape enabled".into(),
                    });
                }
                Ok(())
            }
            "bibtex" => {
                let stem = args.last().ok_or_else(|| Error::Usage {
                    message: "bibtex missing stem".into(),
                })?;
                fs::write(
                    cwd.join(format!("{stem}.bbl")),
                    "\\begin{thebibliography}{1}\n\\bibitem{key} A paper.\n\\end{thebibliography}\n",
                )?;
                Ok(())
            }
            other => Err(Error::Usage {
                message: format!("unexpected tool {other}"),
            }),
        }
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "arxiv-pipeline-{label}-{}-{n}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

fn sample_paper(root: &Path) {
    write(
        &root.join("main.tex"),
        r#"\documentclass{article}
\usepackage{custom}
\usepackage[colorlinks]{hyperref}
% full line comment should vanish
\begin{document}
\input{my-section.tex}
\includegraphics[width=0.5]{figures/plot.eps}
See \includegraphics{figures/plot.eps} again.
Known. % trailing comment stays
\bibliography{references}
\end{document}
"#,
    );
    write(
        &root.join("my-section.tex"),
        "\\section{Results}\nThe result is 42.\n% hidden comment\n",
    );
    write(
        &root.join("custom.sty"),
        "\\ProvidesPackage{custom}\n\\newcommand{\\hello}{hi}\n",
    );
    write(
        &root.join("references.bib"),
        "@article{key, title={Title}, author={A}, year={2020}}\n",
    );
    write(
        &root.join("figures/plot.eps"),
        "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 10 10\n",
    );
}

#[test]
fn packages_a_project_and_keeps_style_files() {
    let tmp = TempDir::new("ok");
    let src = tmp.path().join("paper");
    let dest = tmp.path().join("bundle");
    fs::create_dir_all(&src).unwrap();
    sample_paper(&src);

    let tools = FakeTools::new();
    let mut options = Options::new(src, dest.clone());
    options.remove_hyperref = true;
    let report = convert(&options, &tools).expect("convert");

    let main = fs::read_to_string(dest.join("main.tex")).unwrap();
    assert!(main.contains("The result is 42."));
    assert!(main.contains("\\bibitem{key}"));
    assert!(main.contains("% Added from bbl:"));
    assert!(main.contains("{fig1.pdf}"));
    assert!(main.contains("% trailing comment stays"));
    assert!(main.contains("% \\usepackage[colorlinks]{hyperref}"));
    assert!(!main.contains("\\input{"));
    assert!(!main.contains("\\bibliography{"));
    assert!(!main.contains("full line comment"));
    assert!(!main.contains("% hidden comment"));
    assert!(dest.join("fig1.pdf").is_file());
    assert!(!dest.join("fig1.eps").exists());
    assert!(dest.join("custom.sty").is_file());
    assert!(!dest.join("main_with_href.tex").exists());
    assert!(!dest.join("main_with_href.aux").exists());
    assert!(!dest.join("main_with_href.pdf").exists());
    assert!(!dest.join("references.bib").exists());
    assert!(!dest.join("my-section.tex").exists());
    assert_eq!(report.figures, vec!["fig1.pdf".to_string()]);
    assert!(report.bytes <= options.max_bytes);

    let calls = tools.calls();
    assert!(calls.iter().any(|call| call.starts_with("epstopdf ")));
    assert!(calls
        .iter()
        .any(|call| call.starts_with("pdflatex ") && call.contains("-no-shell-escape")));
    assert!(calls.iter().any(|call| call.starts_with("bibtex ")));
}

#[test]
fn skips_bibtex_and_epstopdf_when_unused() {
    let tmp = TempDir::new("nobib");
    let src = tmp.path().join("paper");
    let dest = tmp.path().join("bundle");
    fs::create_dir_all(&src).unwrap();
    write(
        &src.join("main.tex"),
        "\\documentclass{article}\n\\begin{document}\nHello.\n\\includegraphics{plot.pdf}\n\\end{document}\n",
    );
    write(&src.join("plot.pdf"), "%PDF-1.4\n%already pdf\n");

    let tools = FakeTools::new();
    convert(&Options::new(src, dest.clone()), &tools).unwrap();
    let calls = tools.calls();
    assert!(calls
        .iter()
        .all(|call| !call.starts_with("bibtex ") && !call.starts_with("epstopdf ")));
    assert!(calls.iter().any(|call| call.starts_with("pdflatex ")));
    let main = fs::read_to_string(dest.join("main.tex")).unwrap();
    assert!(main.contains("{fig1.pdf}"));
    assert!(dest.join("fig1.pdf").is_file());
}

#[test]
fn rejects_multiple_bibliographies_before_writing() {
    let tmp = TempDir::new("bibs");
    let src = tmp.path().join("paper");
    let dest = tmp.path().join("bundle");
    fs::create_dir_all(&src).unwrap();
    write(
        &src.join("main.tex"),
        "\\bibliography{one}\n\\bibliography{two}\n",
    );
    write(&src.join("one.bib"), "@article{a, title={A}}\n");
    write(&src.join("two.bib"), "@article{b, title={B}}\n");
    let err = convert(&Options::new(src, dest.clone()), &FakeTools::new()).unwrap_err();
    assert!(
        err.to_string().contains("more than one bibliography"),
        "{err}"
    );
    assert!(!dest.exists());
}

#[test]
fn rejects_paths_that_escape_the_project() {
    let tmp = TempDir::new("escape");
    let src = tmp.path().join("paper");
    let dest = tmp.path().join("bundle");
    fs::create_dir_all(&src).unwrap();
    write(&tmp.path().join("secret.tex"), "secret\n");
    write(&src.join("main.tex"), "\\input{../secret.tex}\n");
    let err = convert(&Options::new(src, dest.clone()), &FakeTools::new()).unwrap_err();
    assert!(err.to_string().contains("outside the project"), "{err}");
    assert!(!dest.exists());
}

#[test]
fn rejects_input_cycles_and_overlapping_dest() {
    let tmp = TempDir::new("cycle");
    let src = tmp.path().join("paper");
    fs::create_dir_all(&src).unwrap();
    write(&src.join("main.tex"), "\\input{a.tex}\n");
    write(&src.join("a.tex"), "\\input{main.tex}\n");
    let dest = tmp.path().join("bundle");
    let err = convert(&Options::new(src.clone(), dest), &FakeTools::new()).unwrap_err();
    assert!(err.to_string().contains("cyclic"), "{err}");

    let nested = src.join("out");
    let err = convert(&Options::new(src, nested), &FakeTools::new()).unwrap_err();
    assert!(err.to_string().contains("separate directories"), "{err}");
}

#[test]
fn refuses_symlink_and_system_destinations() {
    let tmp = TempDir::new("symlink-dest");
    let src = tmp.path().join("paper");
    fs::create_dir_all(&src).unwrap();
    write(
        &src.join("main.tex"),
        "\\begin{document}Hi\\end{document}\n",
    );
    let target = tmp.path().join("target");
    fs::create_dir_all(&target).unwrap();
    write(&target.join("keep.txt"), "safe");
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let err = convert(&Options::new(src.clone(), link), &FakeTools::new()).unwrap_err();
    assert!(err.to_string().contains("refusing"), "{err}");
    assert_eq!(fs::read_to_string(target.join("keep.txt")).unwrap(), "safe");

    let err = convert(&Options::new(src, PathBuf::from("/tmp")), &FakeTools::new()).unwrap_err();
    assert!(err.to_string().contains("refusing"), "{err}");
}

#[test]
fn overwrite_replaces_an_existing_bundle() {
    let tmp = TempDir::new("overwrite");
    let src = tmp.path().join("paper");
    let dest = tmp.path().join("bundle");
    fs::create_dir_all(&src).unwrap();
    write(
        &src.join("main.tex"),
        "\\begin{document}Hi\\end{document}\n",
    );
    let tools = FakeTools::new();
    convert(&Options::new(src.clone(), dest.clone()), &tools).unwrap();
    write(&dest.join("junk.txt"), "junk");

    let err = convert(&Options::new(src.clone(), dest.clone()), &tools).unwrap_err();
    assert!(err.to_string().contains("already exists"), "{err}");
    assert!(dest.join("junk.txt").is_file());

    let mut options = Options::new(src, dest.clone());
    options.overwrite = true;
    convert(&options, &tools).unwrap();
    assert!(!dest.join("junk.txt").exists());
    assert!(dest.join("main.tex").is_file());
}

#[test]
fn enforces_the_size_limit_before_writing() {
    let tmp = TempDir::new("size");
    let src = tmp.path().join("paper");
    let dest = tmp.path().join("bundle");
    fs::create_dir_all(&src).unwrap();
    write(
        &src.join("main.tex"),
        "\\includegraphics{figures/big.eps}\n",
    );
    write(&src.join("figures/big.eps"), "0123456789abcdef");
    let mut options = Options::new(src, dest.clone());
    options.max_bytes = 8;
    let err = convert(&options, &FakeTools::new()).unwrap_err();
    assert!(err.to_string().contains("too large"), "{err}");
    assert!(!dest.exists());
}

#[test]
fn include_and_missing_main_file() {
    let tmp = TempDir::new("include");
    let src = tmp.path().join("paper");
    let dest = tmp.path().join("bundle");
    fs::create_dir_all(&src).unwrap();
    write(&src.join("main.tex"), "\\include{section}\n");
    write(&src.join("section.tex"), "Included.\n");
    convert(&Options::new(src, dest.clone()), &FakeTools::new()).unwrap();
    let main = fs::read_to_string(dest.join("main.tex")).unwrap();
    assert!(main.contains("Included."));
    assert!(!main.contains("\\include"));

    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    let err = convert(
        &Options::new(empty, tmp.path().join("empty-out")),
        &FakeTools::new(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("main.tex"), "{err}");
}

#[test]
fn pdflatex_failure_is_returned() {
    let tmp = TempDir::new("fail");
    let src = tmp.path().join("paper");
    fs::create_dir_all(&src).unwrap();
    write(
        &src.join("main.tex"),
        "\\begin{document}Hi\\end{document}\n",
    );
    let tools = FakeTools {
        calls: Mutex::new(Vec::new()),
        fail_pdflatex: true,
    };
    let err = convert(&Options::new(src, tmp.path().join("bundle")), &tools).unwrap_err();
    assert!(err.to_string().contains("pdflatex"), "{err}");
}
