#!/usr/bin/env python3
"""Summarize trusted-key DOCX latency captures from the Elsa browser harness."""

import argparse
import json
import math
from pathlib import Path


OPERATIONS = ("insert-paragraph-break", "merge-paragraphs", "undo", "redo")
IDENTITY_FIELDS = (
    "pages", "count", "browser", "sourceSha256", "editorVersion", "jadeCoreRevision",
    "wasmSha256", "packagedWorkerSha256", "decorationHelperSha256", "autoCorrect", "renderDebug",
)


def load_capture(path):
    try:
        capture = json.loads(path.read_text(encoding="utf-8"))
        if (capture["cpu"] is not False or capture["presentation"] is not False
                or capture["history"] is not True or capture["decorations"] is not True):
            raise ValueError("expected an ordinary marked edit and history capture")
        if not isinstance(capture["fidelity"], str) or not capture["fidelity"].strip():
            raise ValueError("missing saved document verification")
        identity = {name: capture[name] for name in IDENTITY_FIELDS}
        count = identity["count"]
        if type(count) is not int or count < 1:
            raise ValueError("invalid sample count")
        phases = {}
        for phase in capture["samples"]:
            command = phase["command"]
            if command not in OPERATIONS:
                continue
            if command in phases or len(phase["edits"]) != count:
                raise ValueError(f"unexpected sample count for {command}")
            edits = [(key["applyMs"], key["wasmMs"]) for key in phase["edits"]]
            if any(not math.isfinite(value) or value < 0 for edit in edits for value in edit):
                raise ValueError(f"invalid timing for {command}")
            phases[command] = edits
        if phases.keys() != set(OPERATIONS):
            raise ValueError("missing one or more of the four target operations")
    except (OSError, KeyError, TypeError, ValueError) as error:
        raise ValueError(f"{path}: {error}") from error
    return identity, phases


def distribution(values):
    ordered = sorted(values)
    return {
        "p50": round(ordered[math.ceil(len(ordered) * 0.50) - 1], 3),
        "p95": round(ordered[math.ceil(len(ordered) * 0.95) - 1], 3),
    }


def summarize(paths):
    identity, first = load_capture(paths[0])
    runs = [first]
    for path in paths[1:]:
        other_identity, phases = load_capture(path)
        if other_identity != identity:
            mismatches = [name for name in IDENTITY_FIELDS if other_identity[name] != identity[name]]
            raise ValueError(f"{path}: capture identity differs for {', '.join(mismatches)}")
        runs.append(phases)

    operations = {}
    for command in OPERATIONS:
        by_run = [run[command] for run in runs]
        edits = [edit for run in by_run for edit in run]
        operations[command] = {
            "count": len(edits),
            "under1ms": sum(apply < 1 for apply, _ in edits),
            "applyMs": distribution([apply for apply, _ in edits]),
            "wasmMs": distribution([wasm for _, wasm in edits]),
            "outsideWasmMs": distribution([apply - wasm for apply, wasm in edits]),
            "applyP50PerRunMs": [distribution([apply for apply, _ in run])["p50"] for run in by_run],
        }
    return {"identity": identity, "runs": len(runs), "operations": operations}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", nargs="+", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(summarize(args.capture), indent=2))
    except ValueError as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
