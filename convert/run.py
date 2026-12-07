# File: run.py
# File Created: Saturday, 31st August 2019 3:22:25 pm
# Author: Steven Atkinson (steven@atkinson.mn)

"""
Converter for arXiv
"""

import sys
import os
import argparse
import shutil
from subprocess import DEVNULL, call

from . import files


def _parse_args():
    parser = argparse.ArgumentParser()
    parser.add_argument("src_dir", help="Home directory for the project")
    parser.add_argument(
        "-d", "--dest_dir",
        help="Directory the converted project will be written to")
    parser.add_argument("-o", "--overwrite",
                        help="allow overwriting the destination directory",
                        action="store_true")
    parser.add_argument(
        "--remove-hyperref",
        help="comment out the use of the hyperref package", action="store_true")
    # parser.add_argument("--pdf-figs-only", help="convert all figures to pdf",
    #                     action="store_true")
    args = parser.parse_args()
    if args.dest_dir is None:
        args.dest_dir = args.src_dir + "-converted"
    
    return args


def run():
    args = _parse_args()

    # ===

    if os.path.isdir(args.dest_dir):
        if args.overwrite:
            shutil.rmtree(args.dest_dir)
        else:
            raise RuntimeError("Target directory {} already exists".format(
                args.dest_dir))
    os.makedirs(args.dest_dir)

    main_file = files.main_file(args.src_dir)
    dest_file = args.dest_dir + "/" + main_file
    main_file_with_href = main_file[:-4] + "_with_href.tex"
    src_files = files.needed_files(args.src_dir, main_file)

    # Paste the input files into main (resulting in a single .tex file for the
    # project)
    tex_lines = files.insert_inputs(args.src_dir, main_file)

    # Remove comments
    # TODO also comments that end a line
    tex_lines = files.remove_comments(tex_lines)

    # Flatten figure files, replacing forward slashes with underscores
    # The naming convention is "fig1.pdf", "fig2.eps", etc.
    tex_lines_with_href, dest_fig_files = files.clean_figs(tex_lines, True)
    # args.pdf_figs_only)

    # Checks for \usepackage{hyperref} and comments it out.
    tex_lines = files.comment_hyperref(tex_lines_with_href) \
        if args.remove_hyperref else tex_lines_with_href.copy()

    # Write the file with hyperref:
    files.write_lines_to(tex_lines_with_href, args.dest_dir + "/" +
                           main_file_with_href)

    # Move .sty files:
    for f in src_files["sty"]:
        shutil.copyfile(files.inside(args.src_dir, f),
                        files.inside(args.dest_dir, f))

    # Move the figures:
    for fig_from, fig_to in zip(src_files["figs"], dest_fig_files):
        shutil.copyfile(files.inside(args.src_dir, fig_from),
                        files.inside(args.dest_dir, fig_to))

    # Convert eps'es to pdfs:
    dest_fig_files = files.epss_to_pdfs(args.dest_dir, dest_fig_files)

    # Move the bib:
    n_bibs = len(src_files["bib"])
    if n_bibs == 1:
        bib_dest = files.inside(args.dest_dir, src_files["bib"][0])
        if not os.path.isdir(os.path.dirname(bib_dest)):
            os.makedirs(os.path.dirname(bib_dest))
        shutil.copyfile(files.inside(args.src_dir, src_files["bib"][0]), bib_dest)
    elif n_bibs > 1:
        raise RuntimeError("More than 1 bib found?")

    # Compile to get the bbl. Shell escape is disabled so a hostile TeX file
    # cannot run programs through pdflatex. Asserts are not used: python -O
    # would strip them and ignore a failed compile.
    if call(
        [
            "pdflatex",
            "-no-shell-escape",
            "-interaction=nonstopmode",
            "-halt-on-error",
            main_file_with_href,
        ],
        cwd=args.dest_dir,
        stdin=DEVNULL,
    ) != 0:
        raise RuntimeError("Failed to compile .tex")
    if n_bibs == 1:
        if call(
            ["bibtex", main_file_with_href[:-4]],
            cwd=args.dest_dir,
            stdin=DEVNULL,
        ) != 0:
            raise RuntimeError("Failed to generate .bbl")
        tex_lines = files.insert_bbl(
            tex_lines, args.dest_dir + "/" + main_file_with_href[:-4] + ".bbl")

    # Write the tex file w/o hyperref and w/ bbl inserted.
    files.write_lines_to(tex_lines, dest_file)

    # Remove build products. Keep the flattened TeX, figures, and local .sty
    # files (the style files are still referenced by the flattened source).
    print("Clean up destination directory")
    keep = {main_file}
    keep.update(dest_fig_files)
    keep.update(os.path.basename(f) for f in src_files["sty"])
    for name in os.listdir(args.dest_dir):
        if name in keep:
            continue
        path = os.path.join(args.dest_dir, name)
        if os.path.isfile(path) or os.path.islink(path):
            os.remove(path)

    # Ensure 10MB size requirement:
    doc_size_mb = sum(os.path.getsize(args.dest_dir + "/" + f)
                      for f in os.listdir(args.dest_dir)
                      if os.path.isfile(args.dest_dir + "/" + f)) / 1e6
    if doc_size_mb > 10:
        raise RuntimeError("Document is too large ({}MB)".format(doc_size_mb))

    # Test compiling the document...
