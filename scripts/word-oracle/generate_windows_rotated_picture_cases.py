"""Generate Word rotation fixtures for floating pictures and their wrap extents."""
from itertools import product
import math
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, LABEL, read_seed
from generate_windows_script_cases import write


def rotated_picture_variants():
    for wrap, angle in product(('none', 'square', 'top-bottom'), (0, 30, 90)):
        yield f'word-windows-edge-rotated-picture-{wrap}-deg{angle}-bare', wrap, angle * 10, 'zero', 14
    for wrap, angle, effect in product(('square', 'top-bottom'), (30, 90), ('rotbox', 'extra')):
        yield f'word-windows-edge-rotated-picture-{wrap}-deg{angle}-{effect}', wrap, angle * 10, effect, 14
    for wrap, angle, effect in product(('square', 'top-bottom'), (30, 89, 90, 91, 120, 270), ('zero', 'omitted')):
        if angle != 30 or effect != 'zero':
            name = f'word-windows-edge-rotated-extent-{wrap}-deg{angle}-{effect}'
            yield name, wrap, angle * 10, effect, 14
    for boundary, mode in product((450, 1350, 2250, 3150), (14, 15)):
        for angle in (boundary - 1, boundary, boundary + 1):
            whole, tenth = divmod(angle, 10)
            label = f'{whole}p{tenth}' if tenth else str(whole)
            name = f'word-windows-edge-rotation-sector-deg{label}-compat{mode}'
            yield name, 'square', angle, 'zero', mode



def set_page_offset(xml, axis, offset):
    return re.sub(
        rf'<wp:position{axis}\b.*?</wp:position{axis}>',
        f'<wp:position{axis} relativeFrom="page"><wp:posOffset>{offset * 12700}</wp:posOffset></wp:position{axis}>',
        xml,
    )


def set_rotation(xml, angle_tenths, flip):
    additions = f' rot="{angle_tenths * 6000}"' if angle_tenths else ''
    if flip:
        additions += f' flip{flip}="1"'
    assert xml.count('<a:xfrm>') == 1
    return xml.replace('<a:xfrm>', '<a:xfrm' + additions + '>')


def generate_rotated_pictures(output, fixtures=FIXTURES):
    seed = 'word-windows-edge-text-anchor-flow-square-narrow0-case1'
    width, height = 96, 48
    wraps = {'none': '<wp:wrapNone/>',
             'square': '<wp:wrapSquare wrapText="bothSides"/>',
             'top-bottom': '<wp:wrapTopAndBottom/>'}
    following = ''.join(
        '<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
        + LABEL.format(f'Following paragraph {i}: one two three four five six seven eight nine ten')
        + '</w:p>' for i in (6, 7, 8, 9, 10)
    )
    zero = '<wp:effectExtent l="0" t="0" r="0" b="0"/>'
    for name, wrap, angle, effect, mode in rotated_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        xml = set_page_offset(set_page_offset(xml, 'H', 70), 'V', 150)
        xml = set_rotation(xml, angle, None)
        assert xml.count('cx="533400" cy="533400"') == 2
        xml = xml.replace('cx="533400" cy="533400"', f'cx="{width * 12700}" cy="{height * 12700}"')
        xml = xml.replace(wraps['square'], wraps[wrap])
        assert xml.count(zero) == 1
        if effect == 'omitted':
            xml = xml.replace(zero, '')
        elif effect != 'zero':
            radians = math.radians(angle / 10)
            grow_x = max(0, (width * abs(math.cos(radians)) + height * abs(math.sin(radians)) - width) / 2)
            grow_y = max(0, (width * abs(math.sin(radians)) + height * abs(math.cos(radians)) - height) / 2)
            right = grow_x + (18 if effect == 'extra' else 0)
            bottom = grow_y + (24 if effect == 'extra' else 0)
            tag = ' '.join(f'{side}="{round(value * 12700)}"'
                           for side, value in zip('ltrb', (grow_x, grow_y, right, bottom)))
            xml = xml.replace(zero, f'<wp:effectExtent {tag}/>')
        section = xml.index('<w:sectPr')
        parts['word/document.xml'] = (xml[:section] + following + xml[section:]).encode()
        if mode == 15:
            settings = parts['word/settings.xml']
            key = b'w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="14"'
            assert settings.count(key) == 1
            parts['word/settings.xml'] = settings.replace(key, key.replace(b'="14"', b'="15"'))
        write(output / f'{name}.docx', parts)
        yield name
