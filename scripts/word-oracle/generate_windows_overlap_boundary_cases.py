"""Generate Word overlap specimens around paint layers and contact boundaries."""

from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_mixed_drawing_overlap_cases import mixed_drawing_document
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

WRAPS = {
    'none': '<wp:wrapNone/>',
    'square': '<wp:wrapSquare wrapText="bothSides"/>',
    'vertical': '<wp:wrapTopAndBottom/>',
}


def wrapped_behind_text_variants():
    for wrap, index, flags, mode in product(('square', 'vertical'), (0, 1), ('00', '11'), (14, 15)):
        name = f'word-windows-edge-behind-wrap-picture-{wrap}-shape-none-behind{index}-flags{flags}-compat{mode}'
        seed = f'word-windows-edge-fixed-overlap-picture-{wrap}-shape-none-same-{flags}'
        yield name, seed, index, mode


def generate_wrapped_behind_text_cases(output, fixtures=FIXTURES):
    for name, seed, index, mode in wrapped_behind_text_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        anchors = list(re.finditer(r'<wp:anchor\b.*?</wp:anchor>', xml))
        assert len(anchors) == 2, name
        anchor = anchors[index]
        changed = anchor[0].replace('behindDoc="0"', 'behindDoc="1"')
        assert changed != anchor[0], name
        parts['word/document.xml'] = (xml[:anchor.start()] + changed + xml[anchor.end():]).encode()
        if mode == 14:
            settings, count = re.subn(
                rb'(<w:compatSetting\b(?=[^>]*w:name="compatibilityMode")[^>]*w:val=")15(")',
                rb'\g<1>14\2', parts['word/settings.xml'],
            )
            assert count == 1, name
            parts['word/settings.xml'] = settings
        write(output / f'{name}.docx', parts)
        yield name


def vertical_drawing_contact_variants():
    gaps = ((-2540, 'm200'), (-1270, 'm100'), (-952, 'm075'), (-635, 'm050'), (-318, 'm025'), (0, 'zero'))
    for (gap, label), effect, mode in product(gaps, (0, 3), (14, 15)):
        name = f'word-windows-edge-drawing-vertical-contact-{label}-effect{effect}-compat{mode}'
        yield name, gap, effect, mode


def generate_vertical_drawing_contact_cases(output, fixtures=FIXTURES):
    for name, gap, effect, mode in vertical_drawing_contact_variants():
        variant = (name, 'shape-shape', 'none', 'same', '00', (117, 72, 134, 114 + effect), mode, (42, 42))
        parts = mixed_drawing_document(fixtures, variant)
        text = parts['word/document.xml'].decode()
        first, second = re.finditer(r'<wp:anchor\b.*?</wp:anchor>', text)
        contact = (114 + effect) * 12700
        vertical = rf'(<wp:positionV relativeFrom="page"><wp:posOffset>){contact}(</wp:posOffset>)'
        other, count = re.subn(vertical, rf'\g<1>{contact + gap}\2', second[0])
        assert count == 1, name
        adjusted, count = re.subn(
            r'<wp:effectExtent [^>]*/>', f'<wp:effectExtent l="0" t="0" r="0" b="{effect * 12700}"/>', first[0],
        )
        assert count == 1, name
        parts['word/document.xml'] = (
            text[:first.start()] + adjusted + text[first.end():second.start()] + other + text[second.end():]
        ).encode()
        write(output / f'{name}.docx', parts)
        yield name


def three_picture_mixed_wrap_variants(wrap_orders=(('square', 'none', 'square'), ('none', 'square', 'none'))):
    for wraps, location, flags in product(wrap_orders, ('body', 'right'), ('000', '101')):
        name = f'word-windows-edge-three-picture-mixed-overlap-{location}-{"-".join(wraps)}-flags{flags}'
        seed = f'word-windows-edge-three-picture-overlap-{location}-none-flags{flags}-compat15'
        yield name, seed, wraps


def generate_three_picture_mixed_wrap_cases(output, fixtures=FIXTURES, *, variants=three_picture_mixed_wrap_variants):
    for name, seed, wraps in variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        assert text.count(WRAPS['none']) == 3, name
        settings = iter(wraps)
        parts['word/document.xml'] = re.sub(re.escape(WRAPS['none']), lambda _: WRAPS[next(settings)], text).encode()
        write(output / f'{name}.docx', parts)
        yield name


def fixed_top_bottom_pair_variants():
    positions = ((914400, '72'), (1020445, '80p35'), (1021080, '80p4'), (1021715, '80p45'), (1066800, '84'))
    for first, (offset, label), mode in product(('picture', 'shape'), positions, (14, 15)):
        name = f'word-windows-edge-fixed-top-bottom-lookahead-{first}-y{label}-compat{mode}'
        yield name, first, offset, mode


def fixed_top_bottom_single_variants():
    positions = ((939800, '74'), (962660, '75p8'), (963295, '75p85'), (965200, '76'), (1003300, '79'), (1041400, '82'))
    for offset, label in positions:
        name = f'word-windows-edge-fixed-top-bottom-lookahead-one-picture-auto-y{label}'
        yield name, offset


def fixed_top_bottom_document(fixtures, name, first, offset, mode, *, single=False):
    variant = (name, f'{first}-picture', 'none', 'same', '11', (117, 72, 134, 89), mode, (42, 42))
    parts = mixed_drawing_document(fixtures, variant)
    text = parts['word/document.xml'].decode()
    drawing = r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor></w:drawing></w:r>'
    anchor, other = re.finditer(drawing, text)
    modified = anchor[0].replace(WRAPS['none'], WRAPS['vertical'])
    modified, count = re.subn(
        r'(<wp:positionV relativeFrom="page"><wp:posOffset>)914400(</wp:posOffset>)',
        rf'\g<1>{offset}\2', modified,
    )
    assert count == 1, name
    if single:
        text = text[:other.start()] + text[other.end():]
    text = text[:anchor.start()] + modified + text[anchor.end():]
    if single:
        text = text.replace('w:lineRule="exact"', 'w:lineRule="auto"')
    parts['word/document.xml'] = text.encode()
    return parts


def generate_fixed_top_bottom_pair_cases(output, fixtures=FIXTURES):
    for name, first, offset, mode in fixed_top_bottom_pair_variants():
        write(output / f'{name}.docx', fixed_top_bottom_document(fixtures, name, first, offset, mode))
        yield name


def generate_fixed_top_bottom_single_cases(output, fixtures=FIXTURES):
    for name, offset in fixed_top_bottom_single_variants():
        write(output / f'{name}.docx', fixed_top_bottom_document(fixtures, name, 'picture', offset, 15, single=True))
        yield name


def three_picture_fixed_top_bottom_variants():
    yield from three_picture_mixed_wrap_variants((('vertical', 'none', 'square'),))


def fixed_top_bottom_reference_variants():
    heights = ((914400, '72'), (1021080, '80p4'))
    for reference, (height, label), kind in product(('margin-column', 'simple'), heights, ('picture', 'shape')):
        name = f'word-windows-edge-fixed-top-bottom-lookahead-{kind}-{reference}-y{label}'
        seed = f'word-windows-edge-fixed-top-bottom-lookahead-{kind}-y{label}-compat15'
        yield name, seed, reference, height


def generate_fixed_top_bottom_reference_cases(output, fixtures=FIXTURES):
    for name, seed, reference, height in fixed_top_bottom_reference_variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        anchor = re.search(r'<wp:anchor\b.*?</wp:anchor>', text)
        assert anchor is not None, name
        if reference == 'margin-column':
            changed = set_offset('H', 'column', 57, anchor[0])
            changed, count = re.subn(
                r'<wp:positionV relativeFrom="page"><wp:posOffset>\d+</wp:posOffset></wp:positionV>',
                f'<wp:positionV relativeFrom="margin"><wp:posOffset>{height - 640080}</wp:posOffset></wp:positionV>',
                changed,
            )
        else:
            changed = anchor[0].replace('simplePos="0"', 'simplePos="1"')
            changed, count = re.subn(
                r'<wp:simplePos x="\d+" y="\d+"/>', f'<wp:simplePos x="1485900" y="{height}"/>', changed,
            )
            assert 'simplePos="1"' in changed, name
        assert count == 1, name
        parts['word/document.xml'] = (text[:anchor.start()] + changed + text[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def fixed_top_bottom_legacy_auto_variants():
    for height in ('74', '75p8', '76', '79', '82'):
        seed = f'word-windows-edge-fixed-top-bottom-lookahead-one-picture-auto-y{height}'
        yield seed + '-compat14', seed


def generate_fixed_top_bottom_legacy_auto_cases(output, fixtures=FIXTURES):
    for name, seed in fixed_top_bottom_legacy_auto_variants():
        parts = read_seed(fixtures, seed)
        settings, count = re.subn(
            rb'(<w:compatSetting\b(?=[^>]*w:name="compatibilityMode")[^>]*w:val=")15(")',
            rb'\g<1>14\2', parts['word/settings.xml'],
        )
        assert count == 1, name
        parts['word/settings.xml'] = settings
        write(output / f'{name}.docx', parts)
        yield name
