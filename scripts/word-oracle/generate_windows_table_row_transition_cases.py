"""Generate Windows Word three-row controls for collapsed height transitions."""

import re
from pathlib import Path
from zipfile import ZipFile

from generate_windows_script_cases import write

FIXTURES = Path(__file__).resolve().parents[2] / 'public/fixtures'
ROW_ORDERS = ('exact-minimum-auto', 'exact-auto-minimum',
              'minimum-exact-auto', 'auto-exact-minimum')
GROWING_ROW_ORDERS = ('minimum-auto-minimum', 'auto-minimum-auto')
HEIGHT = {'exact': b'<w:trHeight w:hRule="exact" w:val="600"/>',
          'minimum': b'<w:trHeight w:val="500"/>', 'auto': b''}


def cases(orders=ROW_ORDERS):
    for mode in (12, 14, 15):
        for order in orders:
            for border in (0, 4, 12):
                name = f'word-windows-edge-row-transition-{order}-border{border}-compat{mode}'
                yield name, mode, order.split('-'), border


def aligned_cases():
    for source, mode, _, border in cases(ROW_ORDERS + GROWING_ROW_ORDERS):
        if border == 12:
            for alignment in ('center', 'bottom'):
                name = source.replace(f'-compat{mode}', f'-{alignment}-compat{mode}')
                yield name, source, alignment


def main():
    sources = {}
    for mode in (12, 14, 15):
        source = FIXTURES / f'word-windows-edge-row-edit-above-1-compat{mode}-before.docx'
        with ZipFile(source) as archive:
            sources[mode] = {name: archive.read(name) for name in archive.namelist()}

    for name, mode, rules, border in cases(ROW_ORDERS + GROWING_ROW_ORDERS):
        parts = sources[mode].copy()
        border_tag = (f'<w:insideH w:val="single" w:sz="{border}" w:space="0" w:color="auto"/>'
                      if border else '<w:insideH w:val="nil"/>')
        document, border_count = re.subn(rb'<w:insideH\b[^>]*/>', border_tag.encode(),
                                         parts['word/document.xml'], count=1)
        heights = iter(HEIGHT[rule] for rule in rules)

        def replace_height(match):
            row = match[0]
            height = next(heights)
            if b'<w:trPr' in row:
                row = re.sub(rb'<w:trHeight\b[^>]*/>', b'', row)
                return row.replace(b'</w:trPr>', height + b'</w:trPr>', 1)
            if not height:
                return row
            # A row's table-property exceptions precede its own properties.
            opening = rb'(<w:tr\b[^>]*>(?:\s*<w:tblPrEx\b[^>]*>.*?</w:tblPrEx>)?)'
            return re.sub(opening, lambda tag: tag[1] + b'<w:trPr>' + height + b'</w:trPr>',
                          row, count=1)

        document, row_count = re.subn(rb'<w:tr\b[^>]*>.*?</w:tr>', replace_height, document)
        if border_count != 1 or row_count != 3:
            raise ValueError(f'Unexpected table structure in compatibility mode {mode}')
        parts['word/document.xml'] = document
        write(FIXTURES / f'{name}.docx', parts)

    for name, source, alignment in aligned_cases():
        with ZipFile(FIXTURES / f'{source}.docx') as archive:
            parts = {name: archive.read(name) for name in archive.namelist()}
        parts['word/document.xml'] = parts['word/document.xml'].replace(
            b'</w:tcPr>', f'<w:vAlign w:val="{alignment}"/></w:tcPr>'.encode(),
        )
        write(FIXTURES / f'{name}.docx', parts)


if __name__ == '__main__':
    main()
