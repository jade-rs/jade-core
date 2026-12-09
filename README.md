# jade-core

The Rust engine behind jade, a WYSIWYG DOCX editor targeting Microsoft Office 365 Word compatibility, growing to `.xlsx` and `.pptx`.

This repository holds the engine crates only: OOXML readers and writers, layout, painting, the editing runtime (including the Rust/WASM DOCX entry point), and the headless APIs / CLIs / MCP servers. The browser UI, the IDE, the playground and the spreadsheet / slide browser entry points (`jade-xlsx-editor`, `jade-pptx-editor`) live in a separate repository that consumes this one. The native desktop app (gpui) lives in [jade-rs/jade-office](https://github.com/jade-rs/jade-office).

## Layout

```
crates/
  # format-neutral
  jade-painter/ jade-canvas-painter/ jade-skia-painter/   2D painting trait and backends
  jade-opc/                                               zip container and .rels shared by every OOXML format
  jade-text-layout/                                       line-break rules and a greedy filler
  jade-selection/  jade-diff-align/  jade-preview-plugin-api/  jade-plugins/

  # DOCX / XLSX / PPTX
  jade-docx-*/  jade-xlsx-*/  jade-pptx-*/                reader, writer, layout, render, headless-* (the docx editor is the WASM entry point)
  jade-docx-native-render/  jade-xlsx-native-render/      native (Skia) renderers
  jade-docx-perf/                                         deterministic cost scenarios (see Performance)
third_party/ironcalc-base/                                vendored formula engine
fonts/  public/fixtures/  tests/word-oracle/              test data used by the crate tests
```

## Build

```sh
cargo test --workspace            # engine crates
make wasm                         # crates/jade-docx-editor/pkg (needs wasm-bindgen-cli 0.2.114)
make plugins-release              # sample decoration plugins -> $(PLUGIN_OUT_DIR)
```

`jade-skia-painter`, `jade-docx-native-render` and `jade-xlsx-native-render` are outside the workspace on purpose (they pull in Skia's prebuilt binaries); build them from their own directories.

## Use ruri-30m for Japanese file diffs

Pass `--ruri-30m` to let the native diff CLI use local embeddings to pair rewritten Japanese text. DOCX uses the score for paragraphs and tables, PPTX uses it for slides, shapes, and paragraphs, and XLSX uses it for worksheet rows.

When both sentences have recognizable conditions, the score compares their conditions and actions as well as the complete sentences. The complete action must also meet its own minimum similarity of 0.89. When the conditions differ and both actions have a recognizable object marked by `を`, the objects must also meet a similarity of 0.86. When either sentence has a recognizable condition, the score can also compare their final action phrases. The extractor handles endings such as `てください`, `お待ちください`, `ご提示ください`, and `提出する` or `提出します`.

In DOCX and PPTX paragraphs, a weak character match can pair revisions under the same condition. When both conditions are recognizable and differ, a weak match must meet the complete-action minimum and the object minimum when both objects are available. Different final action phrases also require highly similar conditions. Strong character matches can support revisions that change the requested action. The diff reports edits in paired content.

Use Python 3.12 to install the runtime dependencies and build the CLIs.

```sh
python3.12 -m venv "$HOME/.venvs/jade-ruri"
export JADE_RURI_PYTHON="$HOME/.venvs/jade-ruri/bin/python"
"$JADE_RURI_PYTHON" -m pip install 'torch==2.7.1' 'transformers==4.51.3' 'sentence-transformers==4.1.0'
cargo build -p jade-docx-diff -p jade-pptx-diff -p jade-xlsx-diff --bins
```

```sh
target/debug/jade-docx-diff --ruri-30m OLD.docx NEW.docx
target/debug/pptx-diff --ruri-30m OLD.pptx NEW.pptx
target/debug/xlsx-diff --ruri-30m OLD.xlsx NEW.xlsx
```

The first eligible comparison downloads a pinned version of [ruri-v3-30m](https://huggingface.co/cl-nagoya/ruri-v3-30m) to the Hugging Face cache. You can set `JADE_RURI_MODEL_DIR` to an existing model snapshot for offline use. Text stays on the machine. Each eligible comparison loads the model on CPU. The mode considers text containing kana with 12 to 384 non-space characters and accepts up to 2,048 distinct changed texts per comparison. A model error or an input above that limit fails the opt-in comparison explicitly.

### Reproduce the pairing evaluation

The script generates Office files, runs all three CLIs with and without the flag, and counts correct and false pairs in their JSON output. Each set includes revisions and deletions with similar-topic insertions. The calibration, validation, and follow-up sets contain 20, 12, and 8 cases respectively. The original holdout covers four revisions and four deletions. The clause, paragraph, action form, mixed condition, and action context validation sets each add five revisions and five deletions. They cover shared vocabulary, action changes under the same condition, changes to request endings, and rewrites that express a condition differently. The action context set includes requests with similar conditions and different actions. The action object set adds six revisions and six deletions, including commands that share a final verb but act on different objects.

The 110 synthetic cases contain 57 revisions and 53 deletions. With the pinned model, comparing the action objects reduced false pairs from 11 to 5 each for DOCX and PPTX and from 9 to 5 for XLSX compared with the previous opt-in scorer on the same cases. All three formats retained every previously correct pair. DOCX and PPTX also recovered three intended revisions each.

| Format | Correct revision pairs out of 57 (default → opt-in) | False pairs (default → opt-in) |
| --- | --- | --- |
| DOCX | 21 → 49 | 50 → 5 |
| PPTX | 21 → 49 | 50 → 5 |
| XLSX | 0 → 44 | 0 → 5 |

```sh
"$JADE_RURI_PYTHON" -m pip install python-docx python-pptx openpyxl
"$JADE_RURI_PYTHON" scripts/eval-ruri-diff.py
```

## Performance

Every pull request runs `.github/workflows/perf.yml`: each `jade-docx-perf`
scenario (load, layout, repaint, keystroke, export) on a few fixtures, under
callgrind, on both the base and the head. It comments the instruction counts,
which are deterministic to about 0.1%, and for any scenario that moved by
0.5% or more, the functions that moved. To run one scenario locally:

```sh
cargo build -p jade-docx-perf --profile perf-ci
target/perf-ci/jade-docx-perf keystroke contract.docx   # wall time only
scripts/perf/run-callgrind.sh target/perf-ci/jade-docx-perf out contract.docx   # Linux, needs valgrind
```

## License

MIT. See [LICENSE](LICENSE).

Third-party dependency licenses: see THIRD_PARTY_LICENSES.html (regenerate with `cargo about generate about.hbs --all-features`).

`third_party/ironcalc-base` is vendored upstream code and keeps its own licenses (MIT / Apache-2.0).
