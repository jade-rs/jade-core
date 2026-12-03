"""Build separated-table controls for the effect of Windows Word indentation."""
from pathlib import Path
import re
from zipfile import ZipFile

from generate_windows_script_cases import write
from generate_windows_table_row_cases import MODES, ROW_PREFIX

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-edge-row-spaced-indent-'
ALIGNMENTS = ('center','right')
SPACING = (None,0,80)
INDENTS = (0,400)


def variants():
    for mode in MODES:
        for align in ALIGNMENTS:
            for spacing in SPACING:
                for indent in INDENTS:
                    label = 'omitted' if spacing is None else str(spacing)
                    yield (f'{PREFIX}{align}-spacing{label}-indent{indent}-compat{mode}',
                           mode, align, spacing, indent, None)
    for align in ALIGNMENTS:
        for spacing in (0, 40, 80):
            borders = ('nil', 'heavy', 'normal') if spacing == 40 else ('nil', 'heavy')
            for border in borders:
                yield (f'{PREFIX}{align}-spacing{spacing}-{border}-compat12',
                       12, align, spacing, 0, border)


def generate(output, fixtures=ROOT/'public/fixtures'):
    for case, mode, align, spacing, indent, border in variants():
        with ZipFile(fixtures/f'{ROW_PREFIX}{align}-compat{mode}.docx') as source:
            parts = {name:source.read(name) for name in source.namelist()}
        props = f'<w:jc w:val="{align}"/>'
        if spacing is not None:
            props += f'<w:tblCellSpacing w:w="{spacing}" w:type="dxa"/>'
        if indent:
            props += f'<w:tblInd w:w="{indent}" w:type="dxa"/>'
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(f'<w:jc w:val="{align}"/>', lambda _:props, xml, count=1)
        if count != 1:
            raise ValueError(f'Expected the table alignment for {case}')
        rule = 'w:val="single" w:sz="4" w:color="000000"'
        if border == 'nil':
            xml = xml.replace(rule, 'w:val="nil"')
        elif border == 'heavy':
            xml = xml.replace(rule, rule.replace('w:sz="4"', 'w:sz="12"'))
        parts['word/document.xml'] = xml.encode()
        target = f'{case}.docx'
        write(output / target, parts)
        yield target


if __name__=='__main__':
    for name in generate(ROOT/'public/fixtures'):
        print(name)
