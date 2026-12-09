"""Compare an interior ideographic space at a right picture tab with Windows Word."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess

from check_platform_coordinates import ROOT, compare, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-executable", type=Path, required=True)
    parser.add_argument("--output-directory", type=Path, required=True)
    args = parser.parse_args()

    reference = ROOT / "tests/word-oracle/windows/picture-tab-ideographic-interior.json"
    capture = json.loads(reference.read_bytes())
    require(capture["word_version"] == "16.0.19127.20936", "Unexpected Word version")

    revision_views = {
        "final-no-markup": "--final-view",
        "original-no-markup": "--original-view",
    }
    for expected in capture["fixtures"]:
        name = expected["name"]
        fixture = ROOT / "public/fixtures" / (name + ".docx")
        digest = hashlib.sha256(fixture.read_bytes()).hexdigest()
        require(digest == expected["input_sha256"], f"{name}: fixture differs from Word input")

        view = expected["word_display"]
        require(view in revision_views, f"{name}: unexpected Word display mode {view}")
        output = args.output_directory / name / "native.json"
        output.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [str(args.native_executable.resolve()), str(fixture), str(output), "windows",
             revision_views[view], "--without-formatting-marks", "--without-page-image"],
            check=True, timeout=60,
        )
        actual = json.loads(output.read_bytes())
        require(actual["input_sha256"] == digest, f"{name}: renderer opened a different fixture")
        compare(expected, actual, f"{name} ({view})")


if __name__ == "__main__":
    main()
