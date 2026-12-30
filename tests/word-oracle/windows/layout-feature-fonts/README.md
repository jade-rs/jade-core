# Windows Word font controls

Some Windows runners have neither the optional Japanese font pack nor the
Office font cache. The renderer must measure the same typefaces as Word
even when they are not installed system-wide.

`check_windows_layout_features.py` uses the existing Word PDF for 18 groups.
Three groups require the original XPS export. The charset controls have
only EMF observations, and the PDF subsets for device kerning and Japanese
kana lack shaping data. The XPS archive supplies font resources for those
134 synthetic DOCX files. The print EMF and PDF captures remain the source
of all expected coordinates.

## Capture and replay

1. Open the corresponding files from `public/fixtures` read-only in
   Word for Windows 16.0.19127.20936. Use Print Layout, final revisions,
   no markup and print quality. Repaginate and export the entire document
   as XPS with document properties disabled.
2. Record the DOCX and XPS SHA-256 digests, Word executable digest and
   version, capture time, printer and view in `manifest.json`. Extract
   the programs with `windows_xps_fonts.extract_xps_fonts`. Within each
   group, retain the first XPS in filename order for every distinct sorted
   list of decoded font file digests. This gives 12 original XPS files.
3. Package these files and the manifest together and pin the ZIP SHA-256
   in `check_windows_layout_features.py`. The check validates the source
   document hashes and every decoded program set, then exposes the font
   directory only to the renderer process for the matching inputs.
   No fonts are installed. The temporary directories are removed after
   the group finishes.

Run the following command with a Windows build of the native example.

```powershell
python scripts/word-oracle/check_windows_layout_features.py --native-executable "$env:WORD_COORDINATES_EXE" --output-directory build-artifacts/layout-features --jobs 4
```
