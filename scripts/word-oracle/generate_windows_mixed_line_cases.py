"""Generate Word fixtures for pairs of drawings anchored to a page and a line."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_mixed_drawing_overlap_cases import mixed_drawing_document
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write
from generate_windows_shape_wrap_distance_cases import shape_graphic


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


def small_floating_shape_variants():
    for reference, wrap, kind in product(('page', 'paragraph', 'line'), ('none', 'square'), ('shape', 'textbox')):
        name = f'word-windows-edge-small-floating-{kind}-{reference}-{wrap}'
        yield name, reference, wrap, kind


def generate_small_floating_shape_cases(output, fixtures=FIXTURES):
    for name, reference, wrap, kind in small_floating_shape_variants():
        variant = (name, 'shape-picture', wrap, 'same', '11', (117, 94, 134, 85), 15, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        document = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<wp:anchor\b.*?</wp:anchor>', document))
        assert len(anchors) == 2
        anchor = anchors[0]
        drawing = anchor[0].replace('cy="533400"', 'cy="152400"')
        if reference != 'page':
            drawing = set_offset('V', reference, 4, drawing)
        if kind == 'textbox':
            graphic = (
                shape_graphic('textbox')
                .replace('cx="1219200" cy="609600"', 'cx="533400" cy="152400"')
                .replace('w:val="22"', 'w:val="14"')
                .replace('lIns="127000" tIns="88900" rIns="127000" bIns="88900"',
                         'lIns="12700" tIns="12700" rIns="12700" bIns="12700"')
            )
            drawing, count = re.subn(r'<a:graphic\b.*?</a:graphic>', graphic, drawing)
            assert count == 1
        parts['word/document.xml'] = (document[:anchor.start()] + drawing + document[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def natural_spacing_variants():
    for pair, wrap, rule in product(
        ('picture-shape', 'shape-picture', 'shape-shape'), ('none', 'square'), ('atLeast', 'auto'),
    ):
        name = f'word-windows-edge-mixed-line-spacing-{rule}-{pair}-{wrap}'
        seed = mixed_line_name(pair, 0, wrap, 1 if wrap == 'none' else 2, '00', 15)
        yield name, seed, rule


def generate_natural_spacing_cases(output, fixtures=FIXTURES):
    for name, seed, rule in natural_spacing_variants():
        parts = read_seed(fixtures, seed)
        old = b'w:line="360" w:lineRule="exact"'
        assert old in parts['word/document.xml']
        spacing = f'w:line="360" w:lineRule="{rule}"'.encode()
        parts['word/document.xml'] = parts['word/document.xml'].replace(old, spacing)
        write(output / f'{name}.docx', parts)
        yield name


def short_shape_collision_variants():
    for pair, gap, mode in product(('shape-picture', 'shape-shape'), (10, 14), (14, 15)):
        name = f'word-windows-edge-short-collision-{pair}-gap{gap}-compat{mode}'
        yield name, pair, gap, mode


def generate_short_shape_collision_cases(output, fixtures=FIXTURES):
    for name, pair, gap, mode in short_shape_collision_variants():
        variant = (name, pair, 'none', 'same', '00', (117, 94, 134, 94 + gap), mode, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        document = parts['word/document.xml'].decode()
        anchor = re.search(r'<wp:anchor\b.*?</wp:anchor>', document)
        assert anchor is not None
        drawing = anchor[0].replace('cy="533400"', 'cy="152400"')
        parts['word/document.xml'] = (document[:anchor.start()] + drawing + document[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def auto_terminal_mark_variants():
    for font, size, drawings in product(('Arial', 'Calibri'), (16, 22, 28), (False, True)):
        name = f'word-windows-edge-auto-terminal-mark-{font.lower()}-halfpt{size}-objects{int(drawings)}'
        yield name, font, size, drawings


def generate_auto_terminal_mark_cases(output, fixtures=FIXTURES):
    for name, font, size, drawings in auto_terminal_mark_variants():
        parts = read_seed(fixtures, 'word-windows-edge-mixed-line-spacing-auto-shape-shape-square')
        document = parts['word/document.xml'].decode()
        ends = list(re.finditer(r'</w:pPr>', document))
        assert len(ends) == 4
        offset = ends[1].start()
        mark = (
            f'<w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/>'
            f'<w:sz w:val="{size}"/></w:rPr>'
        )
        document = document[:offset] + mark + document[offset:]
        if not drawings:
            document, count = re.subn(r'<w:r><w:drawing>.*?</w:drawing></w:r>', '', document)
            assert count == 2
        parts['word/document.xml'] = document.encode()
        write(output / f'{name}.docx', parts)
        yield name
