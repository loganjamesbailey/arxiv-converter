# arxiv-converter

Take a multi-file LaTeX project and package it into a directory that is ready to upload to arXiv.
A project in `my-paper` is written to `my-paper-converted` unless you choose another destination.

This repository is a Rust port of Steven Atkinson's Python tool. The license is unchanged (MIT).
The original Python modules remain under `convert/` for reference; the supported interface is the Rust binary.

## Usage

```
cargo run -- path/to/your/my-paper
```

Or, after `cargo build --release`:

```
./target/release/arxiv-converter path/to/your/my-paper
```

Useful flags:

```
arxiv-converter --remove-hyperref -o -d my-paper-arxiv path/to/your/my-paper
```

- `-d` / `--dest-dir` sets the output directory (`--dest_dir` is accepted too).
- `-o` / `--overwrite` replaces an existing destination. The destination must not be a symlink, and it must not be the source tree or a system directory.
- `--remove-hyperref` comments out a `\usepackage{hyperref}` line (with or without options) when that is the only package on the line.

## Requirements

* `pdflatex` and `bibtex` on `PATH`
* `epstopdf` when the project includes EPS figures

`pdflatex` is invoked with `-no-shell-escape`, `-interaction=nonstopmode`, and `-halt-on-error`.

## What the packager does

* Inlines `\input` and `\include` into the main file (`main.tex` or `Main.tex`)
* Drops full-line `%` comments. A `%` later on a code line is left in place
* Flattens figures to `fig1.pdf`, `fig2.pdf`, and so on, and converts EPS files to PDF
* Copies local `.sty` files that the project actually ships
* Runs `pdflatex` and, when the project has a single bibliography, `bibtex`, then pastes the `.bbl` into the TeX source
* Drops the intermediate build files and refuses a bundle larger than 10 MB (10,000,000 bytes)

Paths referenced from the TeX sources have to stay inside the project directory.

## Tests

```
cargo test
```

## Original Python interface

The Python sources implement the same packaging idea and can still be read from `main.py` / `convert/`.
They are not the maintained entrypoint. New work belongs in the Rust crate.
