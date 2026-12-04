"""Generate Word picture collision cases for anchored images."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write


def overlap_stack_variants():
    for wrap, order, reference, flags in product(
        ('none', 'square'), ('fixed-first', 'line-first'), ('line', 'page'), ('01', '10', '00', '11'),
    ):
        if wrap == 'square' and reference == 'line':
            continue
        name = f'word-windows-edge-picture-overlap-{wrap}-{order}-{reference}-flags{flags}'
        yield name, wrap, order, reference, flags


def collision_control_variants():
    positions = (
        ('page-left', 117, 72, 134, 85, 0),
        ('page-body-edge', 490, 72, 507, 85, 0),
        ('page-right', 548, 72, 565, 85, 0),
        ('page-outside', 575, 72, 590, 85, 0),
        ('page-right-lower-first', 548, 91, 565, 72, 0),
        ('near-left-less-x', 134, 72, 117, 85, 0),
        ('vertical-clear', 117, 72, 134, 114, 0),
        ('horizontal-touch', 117, 72, 159, 85, 0),
        ('rotate30', 117, 72, 134, 85, 30),
        ('rotate90', 117, 72, 134, 85, 90),
    )
    for case, x1, y1, x2, y2, angle in positions:
        across_paragraphs = case in ('page-left', 'page-right')
        for behind, paragraphs in product(
            (0, 1) if across_paragraphs else (0,),
            ('same', 'separate') if across_paragraphs else ('same',),
        ):
            name = f'word-windows-edge-collision-control-{case}-behind{behind}-{paragraphs}'
            yield name, behind, paragraphs, ((x1, y1), (x2, y2)), angle


def effect_overlap_variants():
    for layers, extent, mode in product(('01', '10'), ('zero', 'first', 'second'), (14, 15)):
        name = f'word-windows-edge-alternating-overlap-layers{layers}-{extent}-compat{mode}'
        yield name, layers, extent, mode


def picture_overlap_variants():
    yield from overlap_stack_variants()
    yield from collision_control_variants()
    yield from effect_overlap_variants()


def set_overlap(anchor, flag):
    anchor, count = re.subn(r'allowOverlap="[01]"', f'allowOverlap="{flag}"', anchor)
    assert count == 1
    return anchor


def generate_picture_overlap_cases(output, fixtures=FIXTURES):
    for name, wrap, order, reference, flags in overlap_stack_variants():
        seed = f'word-windows-edge-picture-stack-behind0-tie-{order}-same'
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<wp:anchor\b.*?</wp:anchor>', xml))
        assert len(anchors) == 2
        for item, flag in reversed(list(zip(anchors, flags))):
            anchor = set_overlap(item[0], flag)
            if wrap == 'square':
                assert '<wp:wrapNone/>' in anchor
                anchor = anchor.replace('<wp:wrapNone/>', '<wp:wrapSquare wrapText="bothSides"/>')
            if reference == 'page' and 'relativeFrom="line"' in anchor:
                anchor = set_offset('V', 'page', 85, anchor)
            xml = xml[:item.start()] + anchor + xml[item.end():]
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name

    for name, behind, paragraphs, positions, angle in collision_control_variants():
        seed = f'word-windows-edge-picture-stack-behind{behind}-tie-fixed-first-{paragraphs}'
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<wp:anchor\b.*?</wp:anchor>', xml))
        assert len(anchors) == 2
        for index in (1, 0):
            item = anchors[index]
            x, y = positions[index]
            anchor = set_offset('H', 'page', x, set_offset('V', 'page', y, item[0]))
            if index == 1:
                anchor = set_overlap(anchor, 0)
                if angle:
                    anchor = anchor.replace('<a:xfrm>', f'<a:xfrm rot="{angle * 60000}">')
            xml = xml[:item.start()] + anchor + xml[item.end():]
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name

    compatibility = b'w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"'
    for name, layers, extent, mode in effect_overlap_variants():
        parts = read_seed(fixtures, 'word-windows-edge-picture-stack-behind0-tie-fixed-first-same')
        xml = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<wp:anchor\b.*?</wp:anchor>', xml))
        assert len(anchors) == 2
        for index in (1, 0):
            item = anchors[index]
            anchor = set_offset('V', 'page', (72, 85)[index], item[0])
            anchor = anchor.replace('behindDoc="0"', f'behindDoc="{layers[index]}"')
            if index == 1:
                anchor = set_overlap(anchor, 0)
            if extent == ('first', 'second')[index]:
                anchor, count = re.subn(
                    r'<wp:effectExtent [^>]*/>',
                    '<wp:effectExtent l="76200" t="114300" r="228600" b="304800"/>',
                    anchor,
                )
                assert count == 1
            xml = xml[:item.start()] + anchor + xml[item.end():]
        parts['word/document.xml'] = xml.encode()
        if mode == 15:
            settings = parts['word/settings.xml']
            assert settings.count(compatibility) == 1
            parts['word/settings.xml'] = settings.replace(
                compatibility, compatibility.replace(b'="14"', b'="15"'),
            )
        write(output / f'{name}.docx', parts)
        yield name


def line_overlap_variants():
    for order, flags, mode, line in product(
        ('fixed-first', 'line-first'), ('00', '11'), (14, 15), (1, 2),
    ):
        name = f'word-windows-edge-square-line-collision-{order}-flags{flags}-compat{mode}-line{line}'
        yield name, order, flags, mode, line


def generate_line_overlap_cases(output, fixtures=FIXTURES):
    compatibility = b'w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"'
    for name, order, flags, mode, line in line_overlap_variants():
        seed = f'word-windows-edge-picture-stack-behind0-tie-{order}-same'
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor>', xml))
        assert len(anchors) == 2
        for item, flag in reversed(list(zip(anchors, flags))):
            anchor = set_overlap(item[0], flag)
            assert '<wp:wrapNone/>' in anchor
            anchor = anchor.replace('<wp:wrapNone/>', '<wp:wrapSquare wrapText="bothSides"/>')
            if line == 2 and 'relativeFrom="line"' in anchor:
                anchor = '<w:r><w:br/></w:r>' + anchor
            xml = xml[:item.start()] + anchor + xml[item.end():]
        parts['word/document.xml'] = xml.encode()
        if mode == 15:
            settings = parts['word/settings.xml']
            assert settings.count(compatibility) == 1
            parts['word/settings.xml'] = settings.replace(
                compatibility, compatibility.replace(b'="14"', b'="15"'),
            )
        write(output / f'{name}.docx', parts)
        yield name
