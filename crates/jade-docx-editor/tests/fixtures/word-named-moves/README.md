# Selective named move decisions in Microsoft Word

Captured on 2026-12-04 using Microsoft Word for Mac 16.115.2.

`input-body.xml` reconstructs the exact two body paragraphs inserted into a
Word-saved DOCX package. `input.docx` reproduces that package with unrelated
`docProps` metadata removed; its document part is unchanged. Both moves use author A and the same timestamp. Plain
` | ` separators keep the independent ranges distinct. Source text uses `w:t`.
Word opened all four input copies normally, without repair or conversion.

For each fresh copy, open Review, go to the start, and use Next Change once
(source Alpha) or three times (destination Alpha). Click Accept or Reject for
that selected change, then save. The four XML files are the unmodified
`word/document.xml` parts saved by Word; unrelated package metadata is omitted.

All four decisions reduced the review pane from four moved changes to two.
Accept left Alpha only at the destination; Reject left it only at the source.
Both halves of Beta remained tracked. Word renumbered their IDs when saving.
The regression test compares paragraph text and remaining named move markup,
allowing Word's unrelated formatting and ID normalization.

The earlier synthetic adjacent fixture with source `w:delText` required Word
repair and was not used as evidence for this capture.
