"""Writes licenses.txt: the notices of everything that is built into Afterglow.

Run again after changing dependencies: python licenses.py
"""

import collections
import json
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).parent
TARGET = "x86_64-pc-windows-msvc"
NAMES = ("licen", "copying", "notice", "unlicense")
# Packages without a license file, and the package or file here that has their text.
ELSEWHERE = {
    "alloc-stdlib": "alloc-no-stdlib",
    "selectors": "cssparser",  # Both are MPL-2.0.
    "webview2-com": "webview2-license.txt",
    "webview2-com-macros": "webview2-license.txt",
    "webview2-com-sys": "webview2-license.txt",
}


def run(*command):
    done = subprocess.run(
        command, cwd=HERE, capture_output=True, text=True, encoding="utf-8", check=True
    )
    return done.stdout


def used():
    """The packages in the program; Cargo.lock also lists those for tests and other systems."""
    tree = run("cargo", "tree", "--target", TARGET, "-e", "normal", "--prefix", "none", "--format", "{p}")
    names = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    packages = json.loads(run("cargo", "metadata", "--format-version", "1", "--filter-platform", TARGET))
    found = [p for p in packages["packages"] if (p["name"], f"v{p['version']}") in names]
    return sorted((p for p in found if p["name"] != "afterglow"), key=lambda p: p["name"])


def files(folder):
    found = (f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(NAMES))
    return sorted(found)


def read(file):
    return file.read_text(encoding="utf-8", errors="replace").strip()


def main():
    rust = pathlib.Path(run("rustc", "--print", "sysroot").strip(), "share/doc/cargo/LICENSE-MIT")
    parts = [
        "Afterglow is built with the open-source work listed here. Thank you!",
        "Phosphor Icons, https://phosphoricons.com\n\n" + read(HERE / "fonts/Phosphor-LICENSE.txt"),
        "The Rust standard library, https://www.rust-lang.org\n"
        "Copyright (c) The Rust Project Developers\n\n" + read(rust),
    ]
    packages = used()
    folders = {p["name"]: pathlib.Path(p["manifest_path"]).parent for p in packages}
    # Many packages share the same text, so each text is there once.
    texts, names_for = {}, collections.defaultdict(list)
    overview = []
    for package in packages:
        name = f"{package['name']} {package['version']}"
        overview.append(f"{name}: {package['license'] or 'see below'}, {package['repository'] or ''}")
        found = files(folders[package["name"]])
        if not found:
            other = ELSEWHERE.get(package["name"])
            if other is None:
                sys.exit(f"{name} has no license file. Find its text and add it to ELSEWHERE.")
            found = files(folders[other]) if other in folders else [HERE / other]
        for text in map(read, found):
            same = " ".join(text.split())  # They often differ only in their line breaks.
            texts.setdefault(same, text)
            names_for[same].append(name)
    parts.append("Rust packages\n\n" + "\n".join(overview))
    parts += [f"For {', '.join(names_for[same])}:\n\n{text}" for same, text in texts.items()]
    line = "\n\n" + "-" * 80 + "\n\n"
    (HERE / "licenses.txt").write_text(line.join(parts) + "\n", encoding="utf-8", newline="\n")


main()
