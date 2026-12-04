"""Generate Word fixtures for pairs of drawings anchored to a page and a line."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES
from generate_windows_mixed_drawing_overlap_cases import mixed_drawing_document
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write


LINE_CONTROLS = (
    ('picture-shape', 0, 'none', 1, '11'),
    ('shape-picture', 1, 'none', 1, '11'),
    ('picture-shape', 1, 'square', 2, '00'),
    ('shape-shape', 1, 'square', 2, '00'),
)


def mixed_line_name(pair, index, wrap, line, flags, mode):
    order = ('first', 'second')[index]
    return f'word-windows-edge-mixed-line-{pair}-{order}-{wrap}-flags{flags}-compat{mode}-line{line}'


def mixed_line_control_variants():
    for (pair, index, wrap, line, flags), mode in product(LINE_CONTROLS, (14, 15)):
        name = mixed_line_name(pair, index, wrap, line, flags, mode)
        yield name, pair, index, wrap, line, flags, mode


def mixed_line_collision_variants():
    for pair, index, (wrap, line), flags, mode in product(
        ('picture-shape', 'shape-picture', 'shape-shape'), (0, 1),
        (('none', 1), ('square', 1), ('square', 2)), ('00', '11'), (14, 15),
    ):
        if (pair, index, wrap, line, flags) in LINE_CONTROLS:
            continue
        name = mixed_line_name(pair, index, wrap, line, flags, mode)
        yield name, pair, index, wrap, line, flags, mode


def generate_mixed_line_cases(output, variants, fixtures=FIXTURES):
    for name, pair, index, wrap, line, flags, mode in variants():
        variant = (name, pair, wrap, 'same', flags, (117, 72, 134, 85), mode, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        document = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor>', document))
        assert len(anchors) == 2
        anchor = anchors[index]
        positioned = set_offset('V', 'line', 4, anchor[0])
        if line == 2:
            positioned = '<w:r><w:br/></w:r>' + positioned
        parts['word/document.xml'] = (document[:anchor.start()] + positioned + document[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def mixed_line_alignment_variants():
    for (pair, index), align, mode in product(
        (('picture-shape', 0), ('shape-picture', 0), ('picture-shape', 1)),
        ('top', 'center', 'bottom'), (14, 15),
    ):
        order = ('first', 'second')[index]
        name = f'word-windows-edge-mixed-line-align-{pair}-{order}-{align}-compat{mode}'
        yield name, pair, index, align, mode


def generate_mixed_line_alignment_cases(output, fixtures=FIXTURES):
    for name, pair, index, align, mode in mixed_line_alignment_variants():
        variant = (name, pair, 'none', 'same', '11', (117, 72, 134, 85), mode, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        document = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor>', document))
        assert len(anchors) == 2
        anchor = anchors[index]
        positioned, count = re.subn(
            r'<wp:positionV\b.*?</wp:positionV>',
            f'<wp:positionV relativeFrom="line"><wp:align>{align}</wp:align></wp:positionV>',
            anchor[0],
        )
        assert count == 1
        parts['word/document.xml'] = (
            document[:anchor.start()] + '<w:r><w:br/></w:r>' + positioned + document[anchor.end():]
        ).encode()
        write(output / f'{name}.docx', parts)
        yield name
