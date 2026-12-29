# Trusted-key latency on page 300 of a marked DOCX

The target is a p50 below 1 ms for Enter, Backspace paragraph join, Undo, and
Redo. Measure from the trusted `keydown` timestamp through the synchronous
`applyUpdatePayload` call. Run frame-presentation and CPU tracing captures
separately. The Elsa harness compares the saved DOCX paragraph text with its
expected value and exercises the real Worker edit path.

## Capture and summarize

Use the [Elsa paragraph harness at `1637afa`](https://github.com/jlsi/jade-elsa/blob/1637afa367436b226005bbc951b9401ad2c1b2c4/tests/perf/paragraph-profile.spec.ts)
with a built Elsa UI directory for each arm. Build Core with `make wasm-release`
when preparing paired UI assets. Keep the Elsa shell, Worker, and decorator
fixed for Core changes. For SDK changes, keep the WASM fixed. Record both asset
manifests so the expected hashes can be checked against the capture metadata.

From the Elsa checkout, run one ordinary capture per browser launch. Assign a
new output directory to every run. Alternate which build goes first across six
pairs. Use a second set of pairs if the result is close or changes with order.

```sh
ELSA_IME_PAGES=300 ELSA_EDIT_SAMPLES=12 ELSA_EDIT_DECORATIONS=1 ELSA_EDIT_HISTORY=1 \
  ELSA_IME_ASSETS=/path/to/elsa-ui ELSA_IME_OUTPUT=/path/to/run-1 \
  ./node_modules/.bin/playwright test --config playwright.ime-perf.config.ts \
  --grep 'keyboard edit stages'
```

From Core, summarize each build and comparison window separately. The script
checks the captured build and workload identity, keeps the first key of every
run, reports nearest-rank percentiles, and counts keys strictly below 1 ms.
Keep the per-run p50 values for the paired comparison.

```sh
python3 scripts/perf/summarize_paragraph_latency.py /path/to/control/run-*/300-0.json
```

## Reference run

Core `0e174b02bc3859b5783b1671492859203d1ec8db`, Elsa SDK `0.0.135`, and Chromium
`156.0.8078.4`. The six ordinary O3 control launches provided 72 keys per
operation. The document hash was
`c30c1131ed72fe42380e770c63607cfd7dec6e7ccbbedc057d4e067e374bb6b5`.

| Operation | Apply p50 (ms) | Apply p95 (ms) | WASM p50 (ms) | Keys below 1 ms |
| --- | ---: | ---: | ---: | ---: |
| Enter | 3.300 | 10.090 | 2.025 | 0/72 |
| Paragraph join | 2.735 | 13.545 | 0.985 | 1/72 |
| Undo | 1.985 | 3.660 | 0.845 | 2/72 |
| Redo | 2.235 | 9.700 | 0.895 | 2/72 |

Enter's p50 across individual launches ranged from 1.720 to 4.325 ms. The
WASM time is subtracted per key before aggregating `outsideWasmMs`. That field
shows time spent elsewhere in the measured path. An instrumented run measured
0.510 ms p50 for Enter's paragraph surface index update across 22 keys after
the first edit of each launch. A separate CDP trace matched one join response's
message ID from Worker post to main-thread handling and measured 11.917 ms
between them. Across 96 diagnosed keys, zero reached the Worker during the
scheduler's inter-command timer wait.

All four experiments fell short of the acceptance check. Binaryen O4 and a
combined cancellation/edit request lacked consistent gains across run order.
A page bounds index eliminated the repeated height reads, with mixed
key-to-apply results. A dedicated reply port reduced the first join's reply
wait in five of six pairs in the first comparison. In the repeat, Redo's
apply p50 increased in all six pairs. The reference run still exceeds the
target for all four operations.
