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

When both sentences have recognizable conditions, the score compares their conditions and actions as well as the complete sentences. Recognized condition endings include `場合は`, `ときは`, `たら`, `であれば`, and `ならば`. The complete action must meet a similarity of 0.89. When the conditions differ and both actions have a recognizable object marked by `を`, the objects must meet a similarity of 0.86.

The score also compares recognizable final action phrases when either sentence has a condition or when two standalone requests differ in the text before their final actions. Two standalone requests with identical preceding text can pair as an edit to the action. Recognized endings include `てください`, `お待ちください`, `ご提示ください`, `提出する`, and `提出します`.

For conditional instructions with multiple object markers (`を`) before the final verb, the whole sentence, condition, and complete action can support a pair even when the final verbs differ. Each of the three similarities must reach 0.93 for this rule.

In DOCX and PPTX paragraphs, a weak character match can pair revisions under the same condition. When both conditions are recognizable and differ, a weak match must meet the complete-action minimum and the object minimum when both objects are available. Different final action phrases also require highly similar conditions. Strong character matches can support revisions that change the requested action. The diff reports edits in paired content.

For standalone DOCX and PPTX paragraphs with the same wording before a destination or location particle, the final actions must also agree when the particle changes between `に` or `へ` and `で`. For example, this keeps an instruction to return equipment to a storage room separate from one to inspect it there.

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

The script generates Office files, runs all three CLIs with and without the flag, and counts correct and false pairs in their JSON output. The 200 synthetic cases include 104 revisions and 96 deletions with similar-topic insertions.

In DOCX and PPTX paragraphs, a shared condition can support an edit to the action or its object. For weak text matches, the scorer rejects the pair when both the final action and its object have low similarity.

For standalone instructions, the scorer compares source (`から`) and destination (`に` or `へ`) particles when the surrounding wording matches. A change in both direction and action keeps instructions such as sending and receiving separate.

When standalone instructions share the wording before the final verb, including an object followed by a destination or location, the scorer requires closer agreement on the verb. This separates instructions such as keeping and discarding the same record.

Across all three formats, for instructions that share a condition and a location after the object, the scorer checks the objects and final verbs for disagreement. High similarity of both the object and complete action can support a revision even when the final verbs have low similarity.

When two conditions share the wording up to a `が` or `を` particle, the scorer also compares the predicates that follow. With distinct predicates and a full condition similarity below 0.96, an identical final verb requires an object similarity of at least 0.95. For example, this separates instructions to check different numbers depending on whether a document was found.

When the condition changes, the opt-in scorer rejects a pair if both the final verb and its object have low similarity. Low similarity between the conditions and the final verbs can also rule out a pair. This check applies when the wording before the final verb matches or when different predicates follow the same condition prefix.

When two instructions share the wording before the final verb and that wording contains multiple `を` object markers, a changed final verb requires stronger agreement between the conditions. For example, this keeps instructions to open and close an entrance separate when they apply to different events.

For a reworded condition, a matching final verb and high similarity of the whole sentence, action, and object can support a pair even when the average clause score falls short. The condition still needs to meet its own similarity floor. Different predicates after the same condition prefix rule out this path.

When two conditions describe the same movement, such as `退館する` and `建物を出る`, strong action similarity can support a lower condition score. When the final verb matches but its surrounding wording changes, opposite movements such as leaving and entering keep the instructions separate.

| Format | Correct revision pairs out of 104 (default → opt-in) | False pairs (default → opt-in) |
| --- | --- | --- |
| DOCX | 42 → 98 | 119 → 0 |
| PPTX | 42 → 98 | 119 → 0 |
| XLSX | 0 → 97 | 0 → 0 |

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
