"""Generate Windows Word fixtures for wrapping below a text-anchored picture."""
from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_script_cases import write


def wrapped_flow_picture_variants():
    for wrap, case, narrow in product(('square', 'top-bottom'), (1, 2, 3, 4), (0, 1)):
        yield (f'word-windows-edge-text-anchor-flow-{wrap}-narrow{narrow}-case{case}',
               f'word-windows-edge-wrapped-text-anchor-picture-narrow{narrow}-case{case}',
               wrap)


def generate_wrapped_flow_pictures(output, fixtures=FIXTURES):
    for name, seed, wrap in wrapped_flow_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        tag = '<wp:wrapSquare wrapText="bothSides"/>' if wrap == 'square' else '<wp:wrapTopAndBottom/>'
        assert xml.count('<wp:wrapNone/>') == 1
        xml = xml.replace('<wp:wrapNone/>', tag)
        following = ''.join(
            '<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
            + LABEL.format(f'Following paragraph {i}: one two three four five six seven eight nine ten')
            + '</w:p>'
            for i in range(1, 6)
        )
        insert = xml.index('<w:sectPr')
        parts['word/document.xml'] = (xml[:insert] + following + xml[insert:]).encode()
        write(output / f'{name}.docx', parts)
        yield name
