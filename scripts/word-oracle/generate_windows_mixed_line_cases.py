"""Generate Word fixtures for pairs of drawings anchored to a page and a line."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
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
        positioned = line_aligned_run(anchor[0], align)
        parts['word/document.xml'] = (
            document[:anchor.start()] + '<w:r><w:br/></w:r>' + positioned + document[anchor.end():]
        ).encode()
        write(output / f'{name}.docx', parts)
        yield name


def line_aligned_run(run, align):
    positioned, count = re.subn(
        r'<wp:positionV\b.*?</wp:positionV>',
        f'<wp:positionV relativeFrom="line"><wp:align>{align}</wp:align></wp:positionV>',
        run,
    )
    assert count == 1
    return positioned


def shape_line_pitch_variants():
    for height, pitch, align in product((12, 42), (18, 30), ('top', 'center', 'bottom')):
        name = f'word-windows-edge-mixed-line-factor-text-height{height}-pitch{pitch}-{align}'
        yield name, height, pitch, align


def single_picture_alignment_variants():
    for height, align in product((12, 42), ('top', 'center', 'bottom')):
        name = f'word-windows-edge-line-align-context-single-after-text-height{height}-{align}'
        yield name, height, align


def omitted_line_compatibility_variants():
    for seed, _, index, _, mode in mixed_line_alignment_variants():
        if index == 0 and mode == 15:
            yield seed.removesuffix('-compat15') + '-compat-omitted', seed


def generate_shape_line_pitch_cases(output, fixtures=FIXTURES):
    for name, height, pitch, align in shape_line_pitch_variants():
        variant = (name, 'shape-picture', 'none', 'same', '11', (117, 72, 134, 85), 15, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        document = parts['word/document.xml'].decode().replace('w:line="360"', f'w:line="{pitch * 20}"')
        runs = list(re.finditer(r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor></w:drawing></w:r>', document))
        assert len(runs) == 2
        anchor = runs[0]
        aligned = line_aligned_run(anchor[0], align).replace('cy="533400"', f'cy="{height * 12700}"')
        replacement = '<w:r><w:br/></w:r>' + aligned + LABEL.format('After the break')
        parts['word/document.xml'] = (document[:anchor.start()] + replacement + document[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_single_picture_alignment_cases(output, fixtures=FIXTURES):
    for name, height, align in single_picture_alignment_variants():
        variant = (name, 'picture-shape', 'none', 'same', '11', (117, 72, 134, 85), 15, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        document = parts['word/document.xml'].decode()
        runs = list(re.finditer(r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor></w:drawing></w:r>', document))
        assert len(runs) == 2
        anchor, companion = runs
        document = document[:companion.start()] + document[companion.end():]
        aligned = line_aligned_run(anchor[0], align).replace('cy="533400"', f'cy="{height * 12700}"')
        replacement = '<w:r><w:br/></w:r>' + LABEL.format('After the break') + aligned
        parts['word/document.xml'] = (document[:anchor.start()] + replacement + document[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_omitted_line_compatibility_cases(output, fixtures=FIXTURES):
    for name, seed in omitted_line_compatibility_variants():
        parts = read_seed(fixtures, seed)
        settings, count = re.subn(
            rb'<w:compatSetting\b(?=[^>]*w:name="compatibilityMode")[^>]*/>', b'', parts['word/settings.xml'],
        )
        assert count == 1
        parts['word/settings.xml'] = settings
        write(output / f'{name}.docx', parts)
        yield name
