"""Generate Word fixtures for two overlapping floating pictures."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import DRAWING, FIXTURES, LABEL, text_relative_picture_seed
from generate_windows_script_cases import write


def picture_stack_variants():
    for behind, order, paragraphs in product((0, 1), ('fixed-first', 'line-first'), ('same', 'separate')):
        yield (f'word-windows-edge-picture-stack-behind{behind}-tie-{order}-{paragraphs}',
               behind, behind, order, paragraphs, 0, None)
    for behind, order in product((0, 1), ('fixed-first', 'line-first')):
        yield (f'word-windows-edge-picture-stack-behind{behind}-height-{order}',
               behind, behind, order, 'same', 4, None)
        yield (f'word-windows-edge-picture-stack-cross-layer-behind{behind}-{order}',
               behind, 1 - behind, order, 'same', 4, None)
        if behind == 0:
            for id_tag in ('docPr', 'cNvPr'):
                yield (f'word-windows-edge-picture-stack-id-{id_tag.lower()}-{order}',
                       0, 0, order, 'same', 0, id_tag)


def set_offset(axis, reference, points, picture):
    return re.sub(
        rf'<wp:position{axis}\b.*?</wp:position{axis}>',
        f'<wp:position{axis} relativeFrom="{reference}"><wp:posOffset>{points * 12700}</wp:posOffset></wp:position{axis}>',
        picture,
    )


def stack_picture(anchor, behind, height, id_, x, reference, y):
    picture = re.sub(r'\brelativeHeight="[0-9]+"', f'relativeHeight="{height}"', anchor)
    picture = picture.replace('behindDoc="0"', f'behindDoc="{behind}"')
    picture = re.sub(r'(<(?:wp:docPr|pic:cNvPr) id=")[0-9]+', rf'\g<1>{id_}', picture)
    picture = set_offset('H', 'page', x, picture)
    return set_offset('V', reference, y, picture)


def generate_picture_stacks(output, fixtures=FIXTURES):
    seed, opening, section, anchor = text_relative_picture_seed(fixtures)
    for name, fixed_behind, line_behind, order, paragraphs, height_delta, swapped_id in picture_stack_variants():
        fixed = stack_picture(anchor, fixed_behind, 251659264 + height_delta, 921, 117, 'page', 72)
        line = stack_picture(anchor, line_behind, 251659264, 922, 134, 'line', 4)
        if swapped_id:
            prefix = 'wp' if swapped_id == 'docPr' else 'pic'
            fixed = fixed.replace(f'<{prefix}:{swapped_id} id="921"', f'<{prefix}:{swapped_id} id="922"')
            line = line.replace(f'<{prefix}:{swapped_id} id="922"', f'<{prefix}:{swapped_id} id="921"')
        first, second = (fixed, line) if order == 'fixed-first' else (line, fixed)
        body = ''.join(
            '<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
            + LABEL.format(f'Paint order sample line {row}')
            + (DRAWING.format(first) if row == 2 else '')
            + (DRAWING.format(second) if row == (2 if paragraphs == 'same' else 3) else '')
            + '</w:p>'
            for row in range(1, 5)
        )
        parts = seed.copy()
        parts['word/document.xml'] = (opening + body + section + '</w:body></w:document>').encode()
        write(output / f'{name}.docx', parts)
        yield name
