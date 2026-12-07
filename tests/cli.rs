//! Binary argument handling. Packaging itself is covered with a fake toolchain.

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_arxiv-converter"))
}

#[test]
fn help_exits_cleanly() {
    let output = bin().arg("--help").output().expect("run --help");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("arXiv-ready"));
    assert!(stdout.contains("--remove-hyperref"));
}

#[test]
fn missing_source_and_unknown_flag_fail() {
    let missing = bin().output().expect("run with no args");
    assert_eq!(missing.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(stderr.contains("missing source directory"), "{stderr}");

    let unknown = bin().args(["--not-a-flag"]).output().expect("run");
    assert_eq!(unknown.status.code(), Some(1));

    let absent = bin()
        .arg("/no/such/arxiv-converter-source")
        .output()
        .expect("run");
    assert_eq!(absent.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&absent.stderr);
    assert!(
        stderr.contains("not a directory")
            || stderr.contains("main.tex")
            || stderr.contains("error:"),
        "{stderr}"
    );
}
