"""Generate Windows Word three-row controls for collapsed height transitions."""

import re
from pathlib import Path
from zipfile import ZipFile

from generate_windows_script_cases import write

FIXTURES = Path(__file__).resolve().parents[2] / 'public/fixtures'
ROW_ORDERS = ('exact-minimum-auto', 'exact-auto-minimum',
              'minimum-exact-auto', 'auto-exact-minimum')
HEIGHT = {'exact': b'<w:trHeight w:hRule="exact" w:val="600"/>',
          'minimum': b'<w:trHeight w:val="500"/>', 'auto': b''}


def cases():
    for mode in (12, 14, 15):
        for order in ROW_ORDERS:
            for border in (0, 4, 12):
                name = f'word-windows-edge-row-transition-{order}-border{border}-compat{mode}'
                yield name, mode, order.split('-'), border


def main():
    sources = {}
    for mode in (12, 14, 15):
        source = FIXTURES / f'word-windows-edge-row-edit-above-1-compat{mode}-before.docx'
        with ZipFile(source) as archive:
            sources[mode] = {name: archive.read(name) for name in archive.namelist()}

    for name, mode, rules, border in cases():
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
            return re.sub(rb'(<w:tr\b[^>]*>)',
                          lambda tag: tag[1] + b'<w:trPr>' + height + b'</w:trPr>',
                          row, count=1)

        document, row_count = re.subn(rb'<w:tr\b[^>]*>.*?</w:tr>', replace_height, document)
        if border_count != 1 or row_count != 3:
            raise ValueError(f'Unexpected table structure in compatibility mode {mode}')
        parts['word/document.xml'] = document
        write(FIXTURES / f'{name}.docx', parts)


if __name__ == '__main__':
    main()
