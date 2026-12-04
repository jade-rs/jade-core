"""Generate asymmetric paragraph borders on facing pages."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def facing_border_variants():
    for mirror, even_odd, swap in product((0, 1), repeat=3):
        name = f'{PREFIX}facing-swap{swap}-mirror{mirror}-evenodd{even_odd}-after0'
        yield name, mirror, even_odd, swap, 'separate'
    for mirror, swap in product((0, 1), (0, 1, 2)):
        name = f'{PREFIX}facing-swap{swap}-mirror{mirror}-evenodd1-continued-after0'
        yield name, mirror, 1, swap, 'continued'
    for swap in (0, 1):
        name = f'{PREFIX}facing-swap{swap}-mirror0-evenodd1-start-even'
        yield name, 0, 1, swap, 'start-even'


def generate_facing_paragraph_borders(output, fixtures=FIXTURES):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {key: archive.read(key) for key in archive.namelist()}
    source = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
    run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
    labels = [run.replace('Reference before', f'Facing page {i}') for i in range(1, 5)]
    borders = ('<w:pBdr><w:left w:val="single" w:sz="8" w:space="4" w:color="548235"/>'
               '<w:right w:val="double" w:sz="8" w:space="7" w:color="7030A0"/></w:pBdr>')
    properties = borders + '<w:spacing w:after="0"/>'
    settings_source = original['word/settings.xml'].decode()
    for name, mirror, even_odd, swap, kind in facing_border_variants():
        if kind == 'continued':
            page_break = '<w:r><w:br w:type="page"/></w:r>'
            body = f'<w:p><w:pPr>{properties}</w:pPr>{page_break.join(labels)}</w:p>'
        else:
            break_before = '<w:pageBreakBefore/>'
            body = ''.join(f'<w:p><w:pPr>{break_before if i else ""}{properties}</w:pPr>{label}</w:p>'
                           for i, label in enumerate(labels))
        xml = source[:paragraphs[0].start()] + body + source[paragraphs[-1].end():]
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        xml = xml.replace('w:right="1152"', 'w:right="1320"')
        if kind == 'start-even':
            xml = xml.replace('<w:cols', '<w:pgNumType w:start="2"/><w:cols')
        settings = settings_source
        if mirror:
            settings = settings.replace('<w:proofState', '<w:mirrorMargins/><w:proofState')
        if even_odd:
            settings = settings.replace('<w:characterSpacingControl',
                                        '<w:evenAndOddHeaders/><w:characterSpacingControl')
        if swap:
            option = '<w:swapBordersFacingPages/>' if swap == 1 else '<w:swapBordersFacingPages w:val="0"/>'
            settings = settings.replace('<w:compat>', '<w:compat>' + option)
        parts = original.copy()
        parts['word/document.xml'] = xml.encode()
        parts['word/settings.xml'] = settings.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for case in generate_facing_paragraph_borders(FIXTURES):
        print(case)
