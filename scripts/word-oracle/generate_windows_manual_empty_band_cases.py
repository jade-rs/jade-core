"""Generate Windows Word fixtures for empty lines around manual breaks."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_script_cases import write

SEED = 'word-windows-edge-mixed-line-spacing-auto-shape-shape-square'


def empty_band_variants():
    for location, face, drawings, mode in product(
        ('inside', 'terminal'), ('inherit', 'arial8', 'arial14'), ('plain', 'pair'), (14, 15),
    ):
        name = f'word-windows-edge-manual-empty-band-{location}-{face}-{drawings}-compat{mode}'
        yield name, location, face, drawings, mode


def replace_second_paragraph(parts, content):
    document = parts['word/document.xml'].decode()
    p_tags = list(re.finditer(r'<w:p(?:\s[^>]*)?>.*?</w:p>', document))
    assert len(p_tags) == 4
    paragraph = p_tags[1]
    updated = content(paragraph[0])
    parts['word/document.xml'] = (document[:paragraph.start()] + updated + document[paragraph.end():]).encode()


def generate_empty_band_cases(output, fixtures=FIXTURES):
    for name, location, face, drawings, mode in empty_band_variants():
        parts = read_seed(fixtures, SEED)

        def content(paragraph):
            anchors = re.findall(r'<w:r><w:drawing>.*?</w:drawing></w:r>', paragraph)
            assert len(anchors) == 2
            paragraph = re.sub(r'<w:r><w:drawing>.*?</w:drawing></w:r>', '', paragraph)
            tail = paragraph.removesuffix('</w:p>')
            if drawings == 'pair':
                tail += ''.join(drawing.replace('<wp:wrapSquare wrapText="bothSides"/>', '<wp:wrapNone/>')
                                for drawing in anchors)
            properties = ''
            if face != 'inherit':
                halfpoints = 16 if face == 'arial8' else 28
                properties = f'<w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="{halfpoints}"/></w:rPr>'
            tail += f'<w:r>{properties}<w:br/></w:r>'
            if location == 'inside':
                tail += LABEL.format('Visible after the empty band')
            return tail + '</w:p>'

        replace_second_paragraph(parts, content)
        if mode == 14:
            settings, count = re.subn(rb'(w:name="compatibilityMode"[^>]*w:val=")15(")', rb'\g<1>14\2',
                                       parts['word/settings.xml'])
            assert count == 1
            parts['word/settings.xml'] = settings
        write(output / f'{name}.docx', parts)
        yield name
