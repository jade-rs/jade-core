# Word for Mac coordinate regression gate

## Independent Mac and Windows expectations

`platform-coordinates.json` links the same original DOCX bytes to separate
Word for Mac manifests and Windows Word captures. OS differences are expected:
Mac rendering must match the Mac export, and Windows rendering must match the
Windows export for each recorded Word version. Neither reference is replaced
with the other platform's coordinates.

For example, `endnote-mac` retains the Word for Mac 16.114
(16.114.26101123) export and the Windows Word 16.0.19127.20936 export.
The platform regression test loads both original coordinate sets and asserts
that comparing either set with the other platform fails. Each platform's
renderer is separately compared with its own original by these PR jobs:

- **Mac Word browser coordinate match**, on `macos-latest`, checks every
  imported Mac synthetic fixture, including every shared platform case.
- **Mac Word coordinate match**, on `macos-latest`, runs the native Mac
  regression tests described below.
- **Windows Word baselines by version**, on `windows-latest`, renders every
  registered shared case and compares it with the versioned Windows Word EMF,
  PDF text, and separately painted native PDF. Absolute X and Y tolerance
  remains **0.375 pt**, with no origin translation.

These jobs run on every PR; coordinate assertion failures fail the job.
The workflow contract test also requires the Mac browser and shared Windows
comparison steps to remain unconditional, on their respective OS runners,
without allowing failures or narrowing the Mac command to selected cases.
The platform regression suite checks every registered pair independently and
rejects deliberate X and Y displacement in each original coordinate set.
Windows coordinate and editing jobs explicitly use GitHub's fail-fast Bash
shell (`-e -o pipefail`), so an earlier assertion cannot be hidden by a later
successful command in the same step. The workflow contract test requires this
shell on every executable step in both Windows jobs.
The original DOCX and reference hashes are verified, and the existing Mac
tolerances are preserved. Windows captures retain Word version/build and
capture identity rather than overwriting the Mac goldens.

## Independent Windows Word XPS output

`windows/xps-print-observations.json` retains 296 original XPS exports from
Windows Word **16.0.19127.20936**, including the Word executable hash, capture
identity, original DOCX bytes, four Office font program hashes and versions, and the
unchanged Word for Mac **16.114.3** parent reference. The original XPS and
capture metadata remain inside their versioned archive; existing Word PDF and
EMF references remain unchanged.

The Windows baseline job compares the previously rendered live and
export-snapshot coordinates with each XPS original. **283 cases** must match
within **0.375 pt on each axis**. The other **13 cases** remain recorded
coordinate differences; text, character order, glyph counts and page counts
are still required for all 296. The required case list is locked, so replacing
a required case with a pending case fails validation. XPS and PDF are
independent output contexts: passing the XPS comparison does not mark a
pending PDF comparison as correct. The earlier PDF and EMF assertions still
run. A workflow contract requires the XPS gate to run unconditionally after
the three native fixture producers.

## Windows foreground-color span controls

`windows/color-span-observations.json` retains 52 original Word
**16.0.19127.20936** DOCX/PDF/EMF/XPS captures. Four unchanged parent controls
and six run-splitting intervals vary only foreground color and run boundaries;
text, font settings, paragraphs and other DOCX package parts reproduce exactly.
Word's EMF origins are identical across these controls, while its PDF origins
can change with the span boundaries. Each original output is kept separately.

The Windows job requires **52 screen comparisons**, **13 physical PDF
comparisons**, and **13 XPS comparisons** on both live and export snapshots.
The other 39 PDF/XPS coordinate differences remain pending. Original XPS files
and hashes are also verified by the complete capture-integrity gate. Swapping
required and pending cases fails the source tests. Mac sources and reference
coordinates remain unchanged.

## Native Mac regression coverage

`CI / native-macos` runs `word_mac_coordinates` for every pull request, without
Word or a locally installed Office font. It uses the native Skia renderer, the
Mac layout platform, and the repository's Noto Sans JP Regular/Bold faces as
stand-ins for the named document fonts. Other unregistered families fall back
to the first registered face; system fonts are not registered by this test.

The existing body-coordinate assertions run unchanged:

- All 34 probes in `mac-probes-16114`, `mac-probes-20261019` and
  `mac-floating-horizontal-20261030` must preserve the
  captured layout: page count, nonempty glyph count, page/text/order, X and
  painted baseline. Coordinate tolerance is **0.01 pt**. The initial snapshot
  records the behavior of `468c2d3` with this test harness; existing mismatches
  are preserved, not declared correct.
- Nine whole probes already match the Word for Mac PDF reference within
  **0.375 pt** on both axes. They must continue to match: `pairs-kerned`,
  `squeeze-comma`, `squeeze-conditions-compress`, `squeeze-conditions-nocompress`,
  `squeeze-k40-b3`, `squeeze-k5-b2`, `squeeze-plain`, `tab-shrink-comma`, and
  `tab-shrink-kanji` (all with the `word-mac-probe-` prefix). The allowlist is
  explicit; tests never silently select whichever probes currently pass.

Coordinates come from `layout_debug_lines()` after native rendering, converted
from CSS pixels to points. The debug API's documented reporting offset is
removed to recover painted X. There is no Word-driven wrapping, advance-width
replacement, origin alignment, or per-page translation. For PDF comparison
only, whitespace/object placeholders are omitted because PDF extraction omits
those glyphs, and glyphs are sorted by page/text/Y/X to ignore paint order.
The snapshot comparison includes whitespace and preserves capture order.
DOCX, Word-reference and bundled-font SHA-256 hashes must also match.

An additional native gate uses `NativeDocument::capture_full_layout_debug()`
for the two numbering-label probes and four ruby probes. It freezes every
captured auxiliary glyph's page, text, order, X and painted baseline at the same
**0.01 pt** snapshot tolerance, including whitespace. It also checks explicit
label/guide counts (9/5 numbering labels and 15/15/20/20 ruby guides), complete
layout and source inventories, absence of reported uncaptured stories, repeated
capture stability, and unchanged editable-body coordinates. Source DOCX,
Word-reference and bundled-font hashes are pinned. These auxiliary snapshots
preserve the behavior of `3a0c5b2` with the native diagnostic entry point;
they do not assert agreement with Word.

The same required test target also checks the unchanged `header-footer-sections`
fixture against its frozen Mac Word reference: its title page has no footer,
while page two inherits `SHARED FOOTER`. Complete native capture must preserve
that blank first-page footer, the page-two footer, both header texts and the
two-page count. This assertion concerns story selection and painted text; it
does not claim Office-font coordinate agreement. A second required assertion
compares all 163 visible document characters, including 43 header/footer
characters, against the original Word coordinates at the unchanged **0.375 pt**
tolerance, using physical document pages for auxiliary stories. It also checks
all 48 header/footer character origins,
including five actual spaces, from `mac-bold-header-footer-origins.json`. These raw
origins come from the same frozen PDF; both DOCX and PDF hashes are pinned.
The layout unit test bounds each observed advance within 0.01 pt and cumulative
requested-size origins within 1/32 pt. Unknown bold pairs, italic faces and
Windows retain their previous behavior. No existing snapshot is regenerated.
A separate exhaustive unit test covers all variant-presence and flag
combinations, including blank even stories and first-page precedence on an
even-numbered section start.

The required `mac_noto_circle_title_matches_original_word_coordinates` test
also compares all eight characters of `○横浜市市税条例` in the existing
`noto-yokohama_page6` fixture with its original Word PDF coordinates at the
same **0.375 pt** tolerance, with unchanged page count and source hashes.
The leading Noto Sans circle uses the embedded PDF font's 1237/2048-em
advance; `mac-noto-circle-advance.json` records its ToUnicode/cmap/hmtx
provenance. Bold, italic, other families, Windows and oracle-supplied widths
keep their previous behavior. This is a title-row gate only: other known
differences in this document are not declared fixed.

`mac_grid_tall_face_document_paginates_like_word` holds a 265-page exported
statute (`mac-probes-20261107`) to its Word for Mac PDF: the page count, the row
that starts each page, and all 4692 rows' page and text, with baselines within
**0.375 pt**. X is not compared there, because Noto Sans JP Bold's Latin letters
stand in for Arial Unicode MS's; every kanji row is within 0.3 pt in the browser
with the real face. `mac_grid_tall_face_probes_match_word` and
`mac_table_cell_line_units_follow_the_section_grid` hold the probes for each of
its rules to Word directly. Playwright's `word-mac-glyph-parity.spec.ts` repeats
the pagination check in the browser engine.

This is not full Word compatibility coverage. The original
`layout_debug_lines()` capture omits some painted content; the additional
auxiliary snapshot gate covers numbering and ruby in these six probes; the
separate header/footer assertion covers the stories described above. These
34 probes do not cover the full corpus or browser rendering. A native
snapshot guards against changes to current behavior, including current bugs;
it does not prove that the other 25 probes match Word. Relevant follow-ups:

- [#220: unresolved Mac layout rules](https://github.com/jade-rs/jade-core/issues/220)
- [#221: reproducible Office/cloud fonts](https://github.com/jade-rs/jade-core/issues/221)
- [#222: full corpus inventory and complete raw glyph capture](https://github.com/jade-rs/jade-core/issues/222)

## Rules measured on documents outside this repository

Word for Mac 16.118 PDFs of 326 private documents established the rules below.
The documents cannot be published, so synthetic unit tests cover the rules and
no reference PDF is stored here. Replace this gap with captured probes when Word
is next available.

| Construct | Word for Mac 16.118 |
| --- | --- |
| Auto line on a line grid | The line multiple, or the whole pitches the single line needs, whichever is more |
| `w:line="0" w:lineRule="atLeast"` on a line grid | Leaves the grid and takes the face's own line box |
| No `w:sz` in the style cascade | 10pt |
| `balanceSingleByteDoubleByteWidth` | Full-width characters take two tracking intervals; a space that opens a paragraph or flanks a field is half an em |
| Trailing spaces | Left out of the aligned width unless `w:wordWrap` is off |
| Generated numbering label | No automatic East Asian and Latin spacing |
| Number superseded by a tracked deletion | No suffix and no gap before the new number |
| List item under tracked changes | Loses its number only when its paragraph mark is deleted |
| `w:framePr` in a header or footer | Placed as in the body, so a framed page number shares the next paragraph's line |
| Empty paragraph that only ends a section | No line of its own after another paragraph |

### Rules added with Word for Mac 16.118

Synthetic documents exported by Word for Mac 16.118 (26121439) established these
rules, except where a row names another source; the unit tests hold the
measured values. "Mode" is `w:compatibilityMode`.

Lines and fonts:

| Construct | Word for Mac 16.118 |
| --- | --- |
| Blanks beside other text | A space, tab, U+2002, U+2003, U+2005, U+200B or U+3000 does not size the line; a no-break, thin or hair space does |
| Superscript or subscript run | Sizes its line at its own size, not at the reduced one it is drawn at |
| Line of pictures only | No descent |
| Auto `w:line="0"` | No height, on a grid or off it; a paragraph of no height at all is not drawn, but counts in its list. An exact 0 is single spacing |
| `doNotUseHTMLParagraphAutoSpacing` | Uses the numbers beside the auto spacing flags |
| Table cell on a character grid | Lines take the font's own height; tracking counts once beside `w:charSpace` |
| `w:charSpace` on half-width characters | Added whole; half with `balanceSingleByteDoubleByteWidth` |
| `w:w` on MS Mincho and MS Gothic | Applied in steps of 1/128 |
| Missing face with a Japanese name | Yu Gothic, whatever the font table says of it |
| Circled number in Times New Roman, Arial or Century | Cambria Math, not kerned |
| List label with a number in a circle, parentheses or before a full stop (`①`, `⑴`, `⒈`) | The East Asian face, whatever its `w:hint` |
| Synthetic bold | Widens SimSun and Nova Mono by 1/50 em, and nothing under `useWord97LineBreakRules` |
| Half-width voicing mark | A character of its own |
| Fraction of a twip in a paragraph or page length | Dropped |
| Scaled text (`w:w` other than 100) in a Yu face | Sizes its line by the face's OS/2 usWin box, not by its `hhea` one |
| East Asian character missing in a registered face | Takes the line box of the face that draws it (measured with MS Mincho and circled Hangul alone) |
| Multiple line spacing beside a tall list label | Multiplies the text's own line, not what the label adds to it |

Line breaking:

| Construct | Word for Mac 16.118 |
| --- | --- |
| Hyphen-minus, en dash, em dash | A line may end after any of them |
| Character spacing of a line's last character | Counts in the fit |
| Marks that may hang | Include `】`, but not `〉`; another closing mark gives up only the part of its right blank the line needs |
| Marks of text without any language | Hang like Japanese ones. Inside a paragraph a mark before a digit does not (one line, no probe) |
| Marks narrower than an em | Never narrowed; they hang whole |
| Kerned punctuation pair | Closes by half an em in every face, except beside U+3000 or a narrower mark |
| `compressPunctuation` below mode 15 | Lines of every alignment are squeezed. The character that crosses the edge stays while it passes it by at most half the advance of the one before it |
| Bracket under `useAltKinsokuLineBreakRules`, and any mark in a cell | Hangs by no more than its blank half; the bracket rule holds below mode 15 |
| Left tab | The line is filled after it. The tab moves down only when the first character or word after it has no room |
| Centred, right or decimal tab without room | The text starts beside the text before it. A field without a number ends at a decimal stop |
| Text after the last right or centered tab stop | Drawn back until it ends within the line. Beside a drawing, the words that fit are, when not all do |
| Tab beside a drawing | Goes to the far side with the word after it when the near side cannot hold that word |
| Inline drawing after a centered, right or decimal stop | Counts in the text that the stop aligns |
| Tab before a final mark | Gives up as much as half of the mark |
| Automatic hyphen | The part of the word before it may narrow the justified spaces by a sixth. Word's US English points differ from the TeX ones for a few words |
| Half-width `(` below mode 15 | Has to fit whole before a letter or digit, and by half before kana |
| `lineWrapLikeWord6` | Applies in table cells too |

Spacing and justification:

| Construct | Word for Mac 16.118 |
| --- | --- |
| Auto space below mode 15 | Narrows only with `compressPunctuation` |
| Justified spaces below mode 15 | Narrow only with `compressPunctuation`, to half the font's average character width |
| Mixed Japanese and Latin line in mode 15 | Word spaces grow by half their width, then auto spaces by their own width, then every gap alike |
| Justified line with tabs | Only the text after the last tab is spread or squeezed |
| ASCII spaces that start a justified line | Keep their width; U+3000 grows like a character |
| Balanced space after a tab or line break | Half an em |
| Space beside a note mark | Half an em with `balanceSingleByteDoubleByteWidth`; the font's own width without it (the latter: one document, no probe) |
| Space before a mark that may not start a line | The line does not break there (one document, no probe) |
| Dots typed before a number | Stay with the number (one document, no probe) |
| Default tabs of text left of the margin | The grid continues there, at negative multiples too (one document, no probe) |
| Spaces that close the text at a right or center tab | Left out of the alignment (one document, no probe) |
| Word before a later tab | Goes down whole before the tab is placed (one document, no probe) |
| Segoe UI Symbol | The line takes its `hhea` box (one document, no probe) |
| Auto space | Stands beside squared units, not beside Roman numeral characters or kana marks |
| `useWord97LineBreakRules` below mode 15 | No auto space at a character of a field result or hyperlink |
| Auto space after the last character that crosses the edge, mode 15 | Half of it counts as room |
| Auto space of a justified line | Widens beside U+3300–33FF as elsewhere; it is a quarter em after proportional kana |
| Two ASCII spaces with `balanceSingleByteDoubleByteWidth` and East Asian text in Calibri or Times New Roman | Each as wide as the average character of the run's face; in Times New Roman the one beside East Asian text keeps its own width |
| Automatic number under `w:kern` | Not kerned |
| Kana under `w:kern` | Not kerned, with kinsoku or without: `す。` in 10.5pt Yu Mincho is 10.5pt apart |
| Text at a right or centered tab | Aligned without its trailing space, which hangs past the stop |
| Face with its pairs in GPOS alone (Yu Mincho, Yu Gothic) | Kerned with `enableOpenTypeFeatures`, on by default from mode 15. Faces with a `kern` table are always kerned |
| Justified line with a footnote mark | From mode 15 on the other word spaces grow by half their width first, below it to the average character width of their font. Then each side of the mark, a space there included, takes a share as they do |
| Justified line without a space right of a drawing | Set flush with the end of the line |

Tables and drawings:

| Construct | Word for Mac 16.118 |
| --- | --- |
| Cell without a table style or margins | Text starts 0.5pt inside |
| Cell inset | The larger of the margin and half the border; a nested table starts where the cell's text does |
| Paragraph with one decimal stop in a cell | Aligned on it without a tab; a character after an integer stands at the stop |
| `w:vMerge` through whole rows | The merged row keeps its bottom border |
| Drawing anchored in a cell | The cell's text wraps around it in lanes of 18pt or more, and the row holds it. Of two equal lanes `largest` takes the right one, the left one below mode 15 |
| Text box in a drawing group | Laid out like a stand-alone one; the group scales the box, not its text or insets, and a flip never mirrors the text |
| Wrapped drawing in mode 15 | Does not rise above the body |
| Drawing that may not overlap | Moves beside the other one, or below it |
| Drawing beside a floating table with `w:tblOverlap="never"` | Moves beside the table (one document, no probe) |
| Gap beside a square drawing | Holds text from 18pt on. Word was seen to use 25.8pt; 18pt is the limit in table cells. A word too wide for it starts below a drawing with text on both sides, in mode 15 (one document, no probe) |
| Line on both sides of a drawing | An inline picture in one part lowers the baseline of both (one document, no probe) |
| Low drawing in a line of text | The line is at least as tall as a line of the font its run is set in. The rest goes above the text, and a line multiple counts it |
| Extra of a line multiple | Stands below the text, and in mode 15 may reach over a drawing. In modes 12 and 14 the line needs room for it too |
| Space after a paragraph above a drawing | In modes 12 and 14 the last line needs room for it above the drawing, or goes below. In mode 15 it may reach over the drawing |
| Drawing anchored in a paragraph that breaks | Painted on the page of its anchor's line, from the top of the paragraph's part there |
| Drawing that reaches out of its table cell | Cut off at the cell |
| Text box in a drawing group that starts below the page | Its text is left out, even when turning the box brings it back (a turned box alone was measured) |
| Rules of a floating table, mode 15 | Stand inside the place of the table. A table without a right rule keeps 0.75pt for one |
| Text right of a floating table, mode 15 | Keeps the clearance that Word for Windows does |
| Drawing moved beside a table with `w:tblOverlap="never"` | Starts where text beside the table does |
| Autofit table with a width | A column grows to its unbreakable words, drawings and nested tables with their indents, and takes the width from the others. Where they do not all fit, the table grows. Below mode 15 a negative left indent offsets a right one |
| Floating table without `w:horzAnchor` | Placed as with `w:horzAnchor="text"`, not from the page (one document, no probe) |
| `w:hRule="atLeast"` row that breaks | The rest is at least that high again, up to the room on its page |
| Table floating in a cell, mode 15 | Placed from the edges of the cell's text. The text runs beside it and the row holds it |
| Text of a merged cell | Runs beside all its rows and over the page. Vertical text is as long as the rows are high together |
| Autofit column narrower than East Asian characters that may not part | Grows to them, their indents and the margins, rounded up to a twip; the table grows with it |
| Alignment in a cell | Counts the spacing of the last character |
| Manual line break in a justified cell | The line before it is spread unless `doNotExpandShiftReturn` is set |
| `w:tcFitText` | Fits the text to one point less than the cell's text width; the gaps replace the character spacing |
| Vertical text in a cell | Keeps its character spacing, and `w:jc` places it along the height of the cell. An upright glyph sits on the vertical origin its font declares (one document, no probe tells these apart) |
| Row of nothing but parts of merges | Keeps a declared minimum that its own lines fit (one document, no probe) |
| Page-positioned top-and-bottom drawing | The whole page clears it, the text above its anchor too (one document, no probe) |
| Anchor that no longer fits once the page clears its drawing | The page keeps its first layout, and the anchor starts the next page (one document, no probe) |
| Paragraph of a drawing with `allowOverlap="0"` and no room | Starts the next page (one document, no probe) |
| Line of only an inline picture beside a top-and-bottom drawing | Goes wholly below the drawing (one document, no probe) |

Pages, lists and fields:

| Construct | Word for Mac 16.118 |
| --- | --- |
| Paragraph of only a page break without room | Moves to the next page and breaks again there |
| Paragraph that opens with page breaks | Its first-line or hanging indent is on the line after them |
| Page break that opens a paragraph with text | Needs no room of its own, and space before and `w:keepNext` add none. The text keeps its space before on the new page below mode 15, and loses it in mode 15 |
| `splitPgBreakAndParaMark` below mode 15 | The mark after a final page break is an empty line of the new page |
| Hidden paragraph mark | Joins the paragraph to the next one. The joined paragraph has the properties of the last one; a style separator gives it the number and indents of the first. Its number is that of the first paragraph with text, if the last one is numbered too. Hidden numbered paragraphs still count |
| Page background | Adds an empty paragraph to every header |
| `printTwoOnOne` | `w:pgSz` is one page; landscape pages face each other |
| Toggle property in a based-on chain | The nearest style decides |
| `w:numStyleLink` | The levels are those of the definition whose `w:styleLink` names the style |
| Omitted `w:start` | 0. The label for 0 is empty for letters and Roman numerals, and a kanji zero for the kanji formats |
| `w:numId w:val="0"` on a paragraph | Takes away the style's left, first-line and hanging indent, and leaves the paragraph's own |
| `w:firstLineChars="0"` alone | Leaves the list level's indent in place |
| `w:divId` | Adds the left margin of the `div` to the paragraph's indent |
| `EQ \o` with two strings | As wide as the wider one; `\ad` spreads both, the others align the narrower |
| `EQ \o\ac` enclosure | Each argument keeps its own font, size and position, and the line holds both |
| Embedded font (`w:embedRegular`) | Used only when Word has no face of that family. An installed face or one Office can fetch wins, also over a different version |
| Line of a face without East Asian glyphs | As tall as the face's `hhea` ascent, descent and line gap, with the gap above the glyphs. Measured with 33 Latin families |
| Line in `Helvetica` | `hhea` box plus 0.2em above |
| Text in `Times` or `Courier` | Set in Times New Roman or Courier New |

## Running and updating

```sh
cargo test --manifest-path crates/jade-docx-native-render/Cargo.toml --locked --test word_mac_coordinates -- --test-threads=1
```

On coordinate failure, `crates/jade-docx-native-render/target/word-mac-coordinates/`
contains `actual.json` and `differences.txt`, uploaded by the CI failure-artifact
step. Hash/schema/coverage failures report their assertion directly.

Review any intended layout change against Word before updating the snapshot:

```sh
JADE_UPDATE_WORD_MAC_SNAPSHOT=1 cargo test --manifest-path crates/jade-docx-native-render/Cargo.toml --locked --test word_mac_coordinates -- --test-threads=1
```

Updating is forbidden when `CI` is set, and still requires all nine direct Word
comparisons to pass. Commit the reviewed snapshot diff together with the fix;
do not regenerate it merely to silence a failure. Add a direct Word probe to
the allowlist only after all its captured visible glyphs match the reference.


## Freezing newly established compatibility

Every Word-backed layout fix must add its unchanged DOCX and measured Word
reference to a mandatory CI regression test in the same change. Include source,
reference and font identities; assert complete page/text identity and the
relevant layout, rather than checking only that the document opens. Test the
previous implementation first to establish that the new assertion detects the
regression. Add edit/undo/save/reopen coverage in the consuming editor when the
fix affects editing or serialization.

The mode-14/15 horizontal floating-table pair is included in all 34 required
bundled-font snapshots. The captured Office-Arial face remains an additional
local whole-probe comparison; requiring a proprietary font is not a substitute
for the mandatory CI gate. The paired snapshots protect both the corrected
legacy placement and the unchanged modern placement.

A snapshot update is an intentional compatibility decision: review the Word
evidence and each changed glyph/page/hash, commit it with the implementation,
and document the reason. Do not automatically accept new output, increase
tolerances, remove a probe or disable the gate to make CI green. The workflow
contract test also requires the coordinate step to remain unconditional and
failure-blocking on pull requests.


The additional auxiliary snapshot lives in
`mac-native-auxiliary-coordinates.json`. Its initial capture uses the same
bundled-font aliases as the existing gate. Review all coordinate and identity
changes before explicitly updating it with
`JADE_UPDATE_WORD_MAC_AUXILIARY_SNAPSHOT=1` and the command above. This separate
maintenance switch is also forbidden in CI and does not update or relax the
34-probe body snapshot or the nine direct Word comparisons. The complete test
command must pass after either kind of snapshot maintenance.
