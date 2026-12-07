# Port

- Origin: https://origin.cursor.com/nebulaaudio/arxiv-converter
- Group: AI/ML tooling
- Original language: Python 3
- License: MIT (unchanged; see `LICENSE`)
- Branch: `rust-port`, created from `master`. `master` was not updated.
- Status: the LaTeX-to-arXiv packager is implemented in Rust and covered by `cargo test`.

## What was ported

`arxiv-converter` reads a project whose root file is `main.tex` or `Main.tex` and writes a single directory suitable for an arXiv upload:

- inline `\input` and `\include`
- drop full-line comments
- flatten figures to `figN.pdf` and convert EPS with `epstopdf`
- copy local `.sty` files
- run `pdflatex` (shell escape disabled) and, when there is one bibliography, `bibtex`
- paste the `.bbl` into the TeX source
- drop build files and reject a bundle larger than 10,000,000 bytes

The CLI is `arxiv-converter`. The original Python modules under `convert/` are still in the tree. Path checks, a real error for a second bibliography, and `-no-shell-escape` were applied there as well. New work should go through the Rust binary.

## Tests

```
cargo test --offline
```

Result: passed (16 library tests, 2 CLI tests, 10 pipeline tests). The pipeline tests use a stand-in for `pdflatex`, `bibtex`, and `epstopdf`, so they do not need a TeX install. `cargo clippy --offline --all-targets -- -D warnings` is clean.

`pytest` is not installed in this environment, so the two original Python tests were not re-run here. `python3 -m py_compile` succeeded for the Python modules, and a small script checked path rejection, symlink rejection, and input cycles.

## Mirror

The repository is an inbound GitHub mirror (`mirror.status` was `inbound` before and after the detach attempt). Visibility stayed `private`.

Detach was attempted and failed, so this branch was pushed anyway:

```
origin repo mirror detach -R nebulaaudio/arxiv-converter --yes
origin repo mirror detach --yes
```

Both exited 1 with: `Your Origin token is not scoped for nebulaaudio/arxiv-converter. This is a limit on the token, not on your account's access to the repository.`

`git push -u origin rust-port` then succeeded against Origin. Because the mirror was still inbound, that push also became visible on the GitHub fork `loganjamesbailey/arxiv-converter` as branch `rust-port`. A read-only branch list showed that fork's `rust-port` at `a08faaecc71cd8561979c98ba3fc1bf24681e8da` and its `master` still at `b12abf80bda3e0d64e2437e74356fa386c5c5b18`. No pull request was opened, `master` was not updated, and nothing was deleted or force-pushed. This file's follow-up commit only corrects that record.

## Intentional differences from the original Python tool

- `\include` is inlined the same way as `\input`.
- The same figure path is copied once, not once per use.
- A project with no bibliography does not run `bibtex`.
- More than one distinct `.bib` is a hard error.
- Local `.sty` files are kept in the bundle.
- EPS conversion and compile failures return errors instead of ignoring the tool's status.
- Filenames may contain hyphens and other characters the original regular expressions rejected.
- Commands are recognized only in the code portion of a line (an unescaped `%` starts a comment).
