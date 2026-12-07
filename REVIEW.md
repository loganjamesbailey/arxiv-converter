# Review

Review of the Rust port on `rust-port` and the Python sources that remain in the tree.
Line numbers refer to that branch. Severity is about the code as it stands after the fixes below.

## Critical

No open critical findings.

These were fixed in the port:

- Project paths that contain `..`, are absolute, or resolve through a symlink to a file outside the source tree are rejected before they are read or copied. `src/scan.rs:78`, `src/scan.rs:108`, `convert/files.py:30`.
- `pdflatex` is started with `-no-shell-escape` and does not inherit a live stdin. `src/convert.rs:199`, `convert/run.py:104`.
- A destination that is itself a symlink is refused, so `--overwrite` cannot delete the symlink target. `src/convert.rs:306`.
- The Python packager raised a `RuntimeError` object for a second bibliography without raising it, and it used `assert` for compile failures (`python -O` strips asserts). Both now return real errors. `convert/run.py:98`, `convert/run.py:114`.
- Cyclic `\input` / `\include` chains fail instead of recursing without a bound. `src/scan.rs:148`, `convert/files.py:175`.

## High

- `pdflatex` is not a filesystem sandbox. `-no-shell-escape` blocks `\write18`, but TeX can still `\input` absolute paths and `\openout` files. A whole-line `\input{/etc/passwd}` is rejected by the Rust scanner; the same command with other text on the line is left in the file and executed by `pdflatex`. `src/scan.rs:301`, `src/convert.rs:147`. `openin_any` / `openout_any` are not set, because restricting them without a local TeX tree can also block `article.cls`.
- `pdflatex`, `bibtex`, and `epstopdf` are taken from `PATH`. A caller who controls `PATH` chooses which binaries run. Arguments are passed without a shell. `src/toolchain.rs:107`.
- The legacy Python figure and bibliography extractors use `Match.string` (the entire line) and then the first `{` through the last character. A line with an earlier brace, or an `\includegraphics` that is not at column 0, yields the wrong path. The graphics expression's extension test is a character class, not `.eps` or `.pdf`. The Rust scanner does not use these expressions. `convert/files.py:19`, `convert/files.py:111`, `convert/files.py:126`.

## Medium

- Full-line comments are deleted, including a line of `verbatim` or `lstlisting` whose first non-space character is `%`. Trailing comments on a code line are kept, which is the original TODO and also avoids rewriting `\verb`. `src/scan.rs:171`, `convert/files.py:237`.
- `\input` and `\include` are inlined only when the command is the whole line. `\include` does not insert the `\clearpage` or the separate `.aux` file that LaTeX would. `src/scan.rs:292`.
- Only `main.tex` and `Main.tex` are accepted as the root file, and only `.eps` and `.pdf` figures are packaged. `src/scan.rs:34`, `src/scan.rs:498`.
- `--remove-hyperref` comments a line only when `hyperref` is the sole package on that `\usepackage`. `\usepackage{amsmath,hyperref}` is left active. `src/scan.rs:444`.
- The 10 MB check is 10,000,000 bytes, matching the original `size / 1e6 <= 10` test. It is not today's arXiv upload policy, and the Python check still sums only the top level of the destination. `src/lib.rs:20`, `convert/run.py:143`.
- Cleanup removes top-level files and symlinks, not directories created while TeX runs, so a subdirectory written by `pdflatex` stays in the bundle and counts toward the size limit. `src/convert.rs:450`.
- Path checks and the later copy are separate steps. A symlink swapped in between them can still redirect a read. `src/convert.rs:402`.
- `.circleci/config.yml` still runs pytest on Python 3.6 and does not run `cargo test`. `.circleci/config.yml:43`.
- Non-UTF-8 sources are decoded as Latin-1 and written back as UTF-8, so bytes in those files change. `src/scan.rs:72`.

## Low

- `Options.max_bytes` is public, so a library caller can raise the 10 MB ceiling. The CLI always sets `ARXIV_SIZE_LIMIT_BYTES`. `src/convert.rs:26`.
- `insert_bbl` turns a bibliography-parse error into "not a bibliography line" via `.ok()`. Collection uses the same parser and aborts earlier on that error. `src/scan.rs:269`.
- The Python regular expressions are written with invalid escape sequences, so Python 3 warns at import. `convert/files.py:13`.
- The original CircleCI config uploads coverage with a token from the environment and ignores every `*.py` file in `codecov.yml`. Those files were not changed. `.circleci/config.yml:53`, `codecov.yml:8`.
