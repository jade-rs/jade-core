"""Generate mixed-wrap collision specimens with page and paragraph anchors."""

from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

DRAWING_RUN = r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor></w:drawing></w:r>'


def picture_shape_wrap_seed(picture_wrap, shape_wrap, flags):
    if picture_wrap == 'square':
        if flags == '11':
            return 'word-windows-edge-picture-first-vertical-control-shape-same-exact'
        return f'word-windows-edge-picture-first-square-none-shape-same-exact-flags{flags}'
    if picture_wrap == 'none':
        return f'word-windows-edge-line-overlap-order-picture-none-shape-square-same-{flags}'
    return f'word-windows-edge-picture-first-vertical-shape-{shape_wrap}-same-exact-flags{flags}'


def mixed_square_overlap_reference_variants():
    for picture_wrap, reference, flags in product(
        ('square', 'none'), ('first-paragraph', 'second-paragraph', 'legacy-line'), ('00', '11'),
    ):
        shape_wrap = 'none' if picture_wrap == 'square' else 'square'
        name = f'word-windows-edge-overlap-reference-picture-{picture_wrap}-shape-{shape_wrap}-{reference}-{flags}'
        yield name, picture_shape_wrap_seed(picture_wrap, shape_wrap, flags), reference


def generate_mixed_square_overlap_reference_cases(output, fixtures=FIXTURES):
    for name, seed, reference in mixed_square_overlap_reference_variants():
        parts = read_seed(fixtures, seed)
        if reference == 'legacy-line':
            settings, count = re.subn(
                rb'(<w:compatSetting\b(?=[^>]*w:name="compatibilityMode")[^>]*w:val=")15(")',
                rb'\g<1>14\2', parts['word/settings.xml'],
            )
            assert count == 1, name
            parts['word/settings.xml'] = settings
        else:
            text = parts['word/document.xml'].decode()
            anchors = list(re.finditer(r'<wp:anchor\b.*?</wp:anchor>', text))
            index = int(reference == 'second-paragraph')
            anchor = anchors[index]
            offset = 21 if index else 18
            updated = set_offset('V', 'paragraph', offset, anchor[0])
            parts['word/document.xml'] = (text[:anchor.start()] + updated + text[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def page_fixed_mixed_wrap_variants():
    wrap_pairs = (
        ('square', 'none'), ('none', 'square'), ('vertical', 'none'), ('vertical', 'square'),
    )
    for (wrap, other_wrap), timing, flags in product(wrap_pairs, ('same', 'split'), ('00', '11')):
        name = f'word-windows-edge-fixed-overlap-picture-{wrap}-shape-{other_wrap}-{timing}-{flags}'
        yield name, picture_shape_wrap_seed(wrap, other_wrap, flags), timing


def generate_page_fixed_mixed_wrap_cases(output, fixtures=FIXTURES):
    for name, seed, timing in page_fixed_mixed_wrap_variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        offsets = iter((86, 89))
        text, count = re.subn(DRAWING_RUN, lambda match: set_offset('V', 'page', next(offsets), match[0]), text)
        assert count == 2, name
        if timing == 'split':
            _, second = re.finditer(DRAWING_RUN, text)
            this_end = text.index('</w:p>', second.end())
            next_end = text.index('</w:p>', this_end + len('</w:p>'))
            text = text[:second.start()] + text[second.end():next_end] + second[0] + text[next_end:]
        parts['word/document.xml'] = text.encode()
        write(output / f'{name}.docx', parts)
        yield name


def page_fixed_contour_overlap_variants():
    for tag, timing, flags in product(('wrapTight', 'wrapThrough'), ('same', 'split'), ('00', '11')):
        seed = f'word-windows-edge-fixed-overlap-picture-square-shape-none-{timing}-{flags}'
        name = seed.replace('picture-square', 'picture-' + tag.removeprefix('wrap').lower())
        yield name, seed, tag


def generate_page_fixed_contour_overlap_cases(output, fixtures=FIXTURES):
    polygon = ('<wp:wrapPolygon edited="1"><wp:start x="0" y="0"/>'
               '<wp:lineTo x="21600" y="0"/><wp:lineTo x="21600" y="21600"/>'
               '<wp:lineTo x="0" y="21600"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon>')
    for name, seed, tag in page_fixed_contour_overlap_variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml']
        square = b'<wp:wrapSquare wrapText="bothSides"/>'
        assert text.count(square) == 1, name
        parts['word/document.xml'] = text.replace(
            square, f'<wp:{tag} wrapText="bothSides">{polygon}</wp:{tag}>'.encode(),
        )
        write(output / f'{name}.docx', parts)
        yield name
