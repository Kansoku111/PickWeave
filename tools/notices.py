"""Write licenses/THIRD_PARTY_NOTICES.txt for the crates that end up inside the plug-in.

  python tools/notices.py      (run from the project folder; needs cargo)

Where a crate offers a choice, the MIT text is the one included.
"""
import glob
import json
import os
import re
import subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TARGET = "x86_64-pc-windows-msvc"

INTRO = """{name} - third-party notices
{rule}

{name} is its authors' own code.

The "vst3" bindings are generated from the interface headers of the VST 3 SDK
(Copyright (c) Steinberg Media Technologies GmbH).  VST is a registered trademark of
Steinberg Media Technologies GmbH.

The plug-in contains code from the following Rust crates.
"""


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8").stdout


def license_files(folder):
    names = [p for p in glob.glob(os.path.join(folder, "*")) if os.path.isfile(p)
             and os.path.basename(p).upper().startswith(("LICENSE", "LICENCE", "COPYING", "COPYRIGHT"))]
    mit = [p for p in names if "MIT" in os.path.basename(p).upper()]
    if mit:
        return mit[:1]
    others = [p for p in names if "APACHE" not in os.path.basename(p).upper()]
    return sorted(others or names)


def main():
    used = set()
    for line in run("cargo", "tree", "-p", "pickweave", "-e", "normal", "--target", TARGET, "--prefix", "none", "--format", "{p}").splitlines():
        parts = line.split()
        if len(parts) >= 2:
            used.add((parts[0], parts[1].lstrip("v")))
    metadata = json.loads(run("cargo", "metadata", "--format-version", "1"))
    with open(os.path.join(ROOT, "src", "lib.rs"), encoding="utf-8") as handle:
        name = re.search(r'^pub const TITLE: &str = "(.*)";', handle.read(), re.M).group(1)
    out = [INTRO.format(name=name, rule="=" * len(name + " - third-party notices"))]
    missing = []
    for package in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
        if (package["name"], package["version"]) not in used or package["source"] is None:
            continue
        out.append("-" * 72)
        out.append(f'{package["name"]} {package["version"]}   ({package["license"]})')
        if package.get("repository"):
            out.append(package["repository"])
        if package.get("authors"):
            out.append("Authors: " + ", ".join(a.split(" <")[0] for a in package["authors"]))
        files = license_files(os.path.dirname(package["manifest_path"]))
        for path in files:
            with open(path, encoding="utf-8", errors="replace") as handle:
                out.append("")
                out.append(handle.read().strip())
        if not files and package["name"] == "com-scrape-types":
            out.append("")
            out.append("Part of the same repository as the vst3 crate, under the same terms (MIT text below, at vst3).")
        elif not files:
            missing.append(f'{package["name"]} {package["version"]}: {package["license"]}')
        out.append("")
    os.makedirs(os.path.join(ROOT, "licenses"), exist_ok=True)
    with open(os.path.join(ROOT, "licenses", "THIRD_PARTY_NOTICES.txt"), "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(out).rstrip() + "\n")
    print("written; crates without a licence file in their package:", missing or "none")


if __name__ == "__main__":
    main()
