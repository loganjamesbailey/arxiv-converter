//! Command-line entry for the arXiv packaging tool.

#![forbid(unsafe_code)]

use std::env;
use std::process::ExitCode;

use arxiv_converter::{convert, help_text, parse_args, Parsed, SystemToolchain};

fn main() -> ExitCode {
    match parse_args(env::args().skip(1)) {
        Ok(Parsed::Help) => {
            print!("{help}", help = help_text());
            ExitCode::SUCCESS
        }
        Ok(Parsed::Run(options)) => match convert(&options, &SystemToolchain::new()) {
            Ok(report) => {
                println!(
                    "Wrote {} ({} bytes, {} figure{}) to {}",
                    report.main_file,
                    report.bytes,
                    report.figures.len(),
                    if report.figures.len() == 1 { "" } else { "s" },
                    report.dest_dir.display()
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::from(1)
            }
        },
        Err(err) => {
            eprintln!("error: {err}");
            eprintln!("Run with --help for usage.");
            ExitCode::from(1)
        }
    }
}
