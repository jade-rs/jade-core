"""Generate Word close-dash borders at different flow locations."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_close_dash_join_cases import generate_close_dash_sides
from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge
from generate_windows_script_cases import write


def close_divider_spacing_variants():
    for outer, width, kind, padding in product(('dashed', 'double'), (8, 16), ('hairline', 'sized'), (0, 6)):
        seed = f'{PREFIX}hairline-join-close-divider-{outer}-size{width}-{kind}'
        yield seed, f'{seed}-space{padding}', padding


def generate_close_divider_spacing(output, fixtures=FIXTURES):
    def change(box, index, padding):
        return update_edge(box, 'between', lambda edge: edge.replace('w:space="4"', f'w:space="{padding}"'))

    yield from generate_variants(output, fixtures, close_divider_spacing_variants, change)


def close_side_column_variants():
    for kind, width, padding in product(('single', 'double'), (8, 16), (0, 4)):
        seed = f'{PREFIX}hairline-{kind}-size{width}-keep-lines-column'
        name = f'{PREFIX}hairline-join-close-side-{kind}-size{width}-space{padding}-column'
        yield seed, name, padding


def generate_close_side_columns(output, fixtures=FIXTURES):
    yield from generate_close_dash_sides(output, fixtures, variants=close_side_column_variants)


def close_side_origin_variants():
    for width, padding, offset in product((8, 16), (0, 4), (3, 9, 15, 21)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}'
        yield seed, f'{seed}-margin-plus{offset}', offset


def close_side_column_origin_variants():
    for width, padding, offset in product((8, 16), (0, 4), (-17, -13, 3, 11)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}-column'
        direction = 'plus' if offset > 0 else 'minus'
        yield seed, f'{seed}-top-margin-{direction}{abs(offset)}', offset


def generate_close_side_origins(output, fixtures=FIXTURES, variants=close_side_origin_variants):
    for seed, name, offset in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pgMar\b[^>]* w:top=)"(\d+)"',
                             lambda match: f'{match[1]}"{int(match[2]) + offset}"', xml)
        if count != 1:
            raise ValueError(f'Expected one section margin in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_side_exact_line_variants(heights=(280, 315, 350)):
    for width, padding, line in product((8, 16), (0, 4), heights):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}'
        yield seed, f'{seed}-line{line}', line


def close_resumed_pdf_variants():
    return close_side_exact_line_variants((290, 330, 360))


def generate_close_side_exact_lines(output, fixtures=FIXTURES, variants=close_side_exact_line_variants):
    for seed, name, line in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        spacing = '<w:spacing w:before="160" w:after="200"/>'
        if xml.count(spacing) != 3:
            raise ValueError(f'Expected the spacing of three bordered paragraphs in {seed}')
        xml = xml.replace(spacing, f'<w:spacing w:before="160" w:after="200" w:line="{line}" w:lineRule="exact"/>')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_box_foot_variants():
    for width, edge in product((8, 16), ('space0', 'space2', 'space4', 'none')):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space4-line350'
        name = f'{PREFIX}hairline-join-dashed-box-size{width}-bottom-{edge}-line350'
        yield seed, name, edge


def generate_close_box_foot(output, fixtures=FIXTURES):
    def change(box, index, edge):
        for side in ('left', 'right'):
            box = update_edge(box, side, lambda value: value.replace('w:val="dashSmallGap"', 'w:val="dashed"'))
        return update_edge(box, 'bottom', lambda value: (
            '<w:bottom w:val="nil"/>' if edge == 'none'
            else value.replace('w:space="4"', f'w:space="{edge.removeprefix("space")}"')
        ))

    yield from generate_variants(output, fixtures, close_box_foot_variants, change)


def close_leading_pdf_variants():
    for width, padding, offset in product((8, 16), (0, 4), (1, 7, 17, 23)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}'
        yield seed, f'{seed}-margin-minus{offset}', offset


def generate_close_leading_pdf(output, fixtures=FIXTURES):
    for seed, name, offset in close_leading_pdf_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pgMar\b[^>]* w:top=)"(\d+)"',
                             lambda match: f'{match[1]}"{int(match[2]) - offset}"', xml)
        if count != 1:
            raise ValueError(f'Expected one section margin in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_box_minimum_variants():
    for width, padding, line in product((8, 16), (0, 4), (240, 280, 350)):
        base = f'{PREFIX}hairline-join-dashed-box-size{width}-bottom-space{padding}'
        yield f'{base}-line350', f'{base}-minimum{line}', line


def generate_close_box_minimum(output, fixtures=FIXTURES):
    for seed, name, line in close_box_minimum_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        spacing = 'w:line="350" w:lineRule="exact"'
        if xml.count(spacing) != 3:
            raise ValueError(f'Expected three exact-height lines in {seed}')
        xml = xml.replace(spacing, f'w:line="{line}" w:lineRule="atLeast"')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_side_footer_threshold_variants(offsets=(-104, -72, 52)):
    for width, padding, offset in product((8, 16), (0, 4), offsets):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}-line350'
        direction = 'plus' if offset > 0 else 'minus'
        yield seed, f'{seed}-bottom-margin-{direction}{abs(offset)}', offset


def close_side_footer_boundary_variants():
    return close_side_footer_threshold_variants((-87, -82, -77, -67, -62))


def generate_close_side_footer_thresholds(output, fixtures=FIXTURES, variants=close_side_footer_threshold_variants):
    for seed, name, offset in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:pgMar\b[^>]* w:bottom=)"(\d+)"',
                             lambda match: f'{match[1]}"{int(match[2]) + offset}"', xml)
        if count != 1:
            raise ValueError(f'Expected one section margin in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_side_compound_variants():
    for width, (first, second) in product((8, 16), ((280, 350), (350, 315))):
        base = f'{PREFIX}hairline-join-close-side-double-size{width}'
        yield f'{base}-space4-line{first}', f'{base}-compound-{first}-{second}', f'{base}-space4-line{second}'


def generate_close_side_compounds(output, fixtures=FIXTURES):
    def document_parts(seed):
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        body = re.fullmatch(r'(.*?<w:body>)(.*?)(<w:sectPr\b.*)', xml, re.S)
        if body is None or not body[2].startswith('<w:p><w:pPr></w:pPr>'):
            raise ValueError(f'Expected one body with an initial reference paragraph in {seed}')
        return parts, body.groups()

    for seed, name, second in close_side_compound_variants():
        parts, (opening, first_body, ending) = document_parts(seed)
        _, (_, second_body, _) = document_parts(second)
        next_page = second_body.replace('<w:pPr></w:pPr>', '<w:pPr><w:pageBreakBefore/></w:pPr>', 1)
        parts['word/document.xml'] = (opening + first_body + next_page + ending).encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_side_column_page_variants():
    for width, height in product((8, 16), (3420, 3500)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space4-column'
        yield seed, f'{seed}-paper{height}', height


def generate_close_side_column_pages(output, fixtures=FIXTURES):
    for seed, name, height in close_side_column_page_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        previous = 'w:h="3900"'
        if xml.count(previous) != 1:
            raise ValueError(f'Expected one original paper height in {seed}')
        parts['word/document.xml'] = xml.replace(previous, f'w:h="{height}"').encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_side_dashed_divider_variants():
    for width, padding in product((8, 16), (0, 4)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}-line330'
        yield seed, f'{seed}-dashed-divider'


def generate_close_side_dashed_dividers(output, fixtures=FIXTURES):
    for seed, name in close_side_dashed_divider_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:between\b[^>]* w:val=)"double"', r'\1"dashed"', xml)
        if count != 3:
            raise ValueError(f'Expected three matching dividers in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_side_divider_padding_variants():
    for width, kind, padding in product((8, 16), ('double', 'dashed'), (1, 2, 3)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space4-line330'
        yield seed, f'{seed}-between-{kind}-pad{padding}', kind, padding


def generate_close_side_divider_paddings(output, fixtures=FIXTURES):
    for seed, name, kind, padding in close_side_divider_padding_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()

        def update(match):
            edge = match[0]
            if 'w:val="double"' not in edge or 'w:space="4"' not in edge:
                raise ValueError(f'Unexpected divider in {seed}')
            return edge.replace('w:val="double"', f'w:val="{kind}"').replace('w:space="4"', f'w:space="{padding}"')

        xml, count = re.subn(r'<w:between\b[^>]*/>', update, xml)
        if count != 3:
            raise ValueError(f'Expected three matching dividers in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_leading_tail_variants():
    for width, padding, after in product((8, 16), (0, 4), (153, 174, 205, 227)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}-line330'
        yield seed, f'{seed}-leading-after{after}', after


def generate_close_leading_tails(output, fixtures=FIXTURES):
    for seed, name, after in close_leading_tail_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        spacing = 'w:after="200" w:line="330"'
        if xml.count(spacing) != 3:
            raise ValueError(f'Expected one line height in the three bordered paragraphs in {seed}')
        parts['word/document.xml'] = xml.replace(spacing, f'w:after="{after}" w:line="330"', 1).encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_closing_tail_variants():
    for width, padding, bottom in product((8, 16), (0, 4), (1, 2, 3, 5)):
        seed = f'{PREFIX}hairline-join-close-side-double-size{width}-space{padding}-line330'
        yield seed, f'{seed}-closing-pad{bottom}', bottom


def generate_close_closing_tails(output, fixtures=FIXTURES):
    for seed, name, bottom in close_closing_tail_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:bottom\b[^>]* w:space=)"\d+"',
                             lambda match: f'{match[1]}"{bottom}"', xml)
        if count != 3:
            raise ValueError(f'Expected three matching bottom borders in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_tail_width_variants():
    for width, padding, bottom in product((6, 12), (0, 4), (1, 3)):
        base = f'{PREFIX}hairline-join-close-side-double-size'
        seed = f'{base}8-space{padding}-line330'
        yield seed, f'{base}{width}-space{padding}-line330-closing-pad{bottom}', width, bottom


def generate_close_tail_width_controls(output, fixtures=FIXTURES):
    for seed, name, width, bottom in close_tail_width_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, sides = re.subn(r'(<w:(?:left|right)\b[^>]* w:sz=)"8"',
                             lambda match: f'{match[1]}"{width}"', xml)
        xml, bottoms = re.subn(r'(<w:bottom\b[^>]* w:space=)"\d+"',
                               lambda match: f'{match[1]}"{bottom}"', xml)
        if (sides, bottoms) != (6, 3):
            raise ValueError(f'Expected the sides and bottoms of three boxes in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_interior_tile_origin_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size16-space4-line360'
    for offset in (-144, -108, -72, -36, -13, -5, 3, 11, 36, 72, 108, 144):
        direction = 'plus' if offset > 0 else 'minus'
        yield seed, f'{seed}-shift{direction}{abs(offset)}', offset


def generate_close_interior_tile_origins(output, fixtures=FIXTURES):
    for seed, name, offset in close_interior_tile_origin_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()

        def move(match):
            margins = match[0]
            if 'w:top="1008"' not in margins or 'w:bottom="1008"' not in margins:
                raise ValueError(f'Unexpected section margins in {seed}')
            return margins.replace('w:top="1008"', f'w:top="{1008 + offset}"').replace(
                'w:bottom="1008"', f'w:bottom="{1008 - offset}"',
            )

        xml, count = re.subn(r'<w:pgMar\b[^>]*/>', move, xml)
        if count != 1:
            raise ValueError(f'Expected one section in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_leading_width_variants():
    for width, padding, after in product((6, 12), (0, 4), (153, 227)):
        base = f'{PREFIX}hairline-join-close-side-double-size'
        seed = f'{base}8-space{padding}-line330'
        yield seed, f'{base}{width}-space{padding}-line330-leading-after{after}', width, after


def generate_close_leading_width_controls(output, fixtures=FIXTURES):
    for seed, name, width, after in close_leading_width_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, sides = re.subn(r'(<w:(?:left|right)\b[^>]* w:sz=)"8"',
                             lambda match: f'{match[1]}"{width}"', xml)
        spacing = 'w:after="200" w:line="330"'
        if sides != 6 or xml.count(spacing) != 3:
            raise ValueError(f'Expected the sides and spacing of three boxes in {seed}')
        parts['word/document.xml'] = xml.replace(spacing, f'w:after="{after}" w:line="330"', 1).encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_auto_column_fit_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    for kind, padding, columns in product(('close', 'dash'), (0, 2, 4), (1, 2)):
        yield seed, f'{seed}-auto-fit-{kind}-bottom{padding}-cols{columns}', kind, padding, columns


def generate_close_auto_column_fit(output, fixtures=FIXTURES):
    for seed, name, kind, padding, columns in close_auto_column_fit_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        if kind == 'dash':
            if xml.count('w:val="dashSmallGap"') != 6:
                raise ValueError(f'Expected six close-dash sides in {seed}')
            xml = xml.replace('w:val="dashSmallGap"', 'w:val="dashed"')
        xml, count = re.subn(r'(<w:bottom\b[^>]* w:space=)"4"',
                             lambda match: f'{match[1]}"{padding}"', xml)
        old_height = 'w:h="3900"'
        old_columns = '<w:cols w:space="720" w:num="2"/>'
        if count != 3 or xml.count(old_height) != 1 or xml.count(old_columns) != 1:
            raise ValueError(f'Expected three box borders in a two-column section in {seed}')
        xml = xml.replace(old_height, 'w:h="3500"')
        if columns == 1:
            xml = xml.replace(old_columns, '<w:cols w:space="720"/>')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_narrow_column_variants():
    for width, padding, height in product((6, 12), (0, 4), (3420, 3500)):
        base = f'{PREFIX}hairline-join-close-side-double-size'
        yield f'{base}8-space{padding}-column', f'{base}{width}-space{padding}-column-paper{height}', width, height, None


def close_narrow_column_origin_variants(origins=(991, 1001, 1015, 1025), *, suffix='origin'):
    base = f'{PREFIX}hairline-join-close-side-double-size'
    for width, padding, origin in product((6, 12), (0, 4), origins):
        seed = f'{base}8-space{padding}-column'
        name = f'{base}{width}-space{padding}-column-{suffix}{origin}'
        yield seed, name, width, 3500 + origin - 1008, origin


def close_narrow_terminal_phase_variants():
    yield from close_narrow_column_origin_variants((996, 998, 1000, 1002, 1004),
                                                  suffix='terminal-origin')


def generate_close_narrow_columns(output, fixtures=FIXTURES, *, variants=close_narrow_column_variants):
    for seed, name, width, height, origin in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(r'(<w:(?:left|right)\b[^>]* w:sz=)"8"',
                             lambda match: f'{match[1]}"{width}"', xml)
        if count != 6 or xml.count('w:h="3900"') != 1:
            raise ValueError(f'Expected six side edges and one original page height in {seed}')
        xml = xml.replace('w:h="3900"', f'w:h="{height}"')
        if origin is not None:
            if xml.count('w:top="1008"') != 1:
                raise ValueError(f'Expected the original top margin in {seed}')
            xml = xml.replace('w:top="1008"', f'w:top="{origin}"')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_mask_sampling_variants():
    base = f'{PREFIX}hairline-join-close-side-double-size'
    for width, padding, origin in product((9, 13), (0, 4), (1007, 1013)):
        seed = f'{base}8-space{padding}-column'
        name = f'{base}{width}-space{padding}-column-mask-origin{origin}'
        yield seed, name, width, 3500 + origin - 1008, origin


def generate_close_mask_sampling_cases(output, fixtures=FIXTURES):
    yield from generate_close_narrow_columns(output, fixtures, variants=close_mask_sampling_variants)


def close_auto_stroke_fit_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    for height, stroke, columns in product((3480, 3500, 3520), (4, 16), (1, 2)):
        yield seed, f'{seed}-auto-limit-paper{height}-stroke{stroke}-cols{columns}', height, stroke, columns, None


def close_auto_leading_fit_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    for height, stroke, line in product((3470, 3490, 3510, 3530), (4, 16), (240, 276, 360)):
        yield seed, f'{seed}-auto-leading-paper{height}-stroke{stroke}-line{line}', height, stroke, 2, line


def close_auto_compat15_fit_variants():
    for seed, name, height, stroke, columns, line in close_auto_stroke_fit_variants():
        yield seed, name.replace('-auto-limit-', '-auto-compat15-'), height, stroke, columns, line


def generate_close_auto_fit_controls(output, variants, fixtures=FIXTURES, *, compatibility=None):
    for seed, name, height, stroke, columns, line in variants:
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()

        def bottom(match):
            edge, count = re.subn(r' w:sz="\d+"', f' w:sz="{stroke}"', match[0])
            if count != 1:
                raise ValueError(f'Expected a bottom stroke in {seed}')
            return edge.replace(' w:space="4"', ' w:space="3"')

        xml, count = re.subn(r'<w:bottom\b[^>]* w:space="4"[^>]*/>', bottom, xml)
        old_columns = '<w:cols w:space="720" w:num="2"/>'
        if count != 3 or xml.count('w:h="3900"') != 1 or xml.count(old_columns) != 1:
            raise ValueError(f'Expected three box borders in a two-column section in {seed}')
        xml = xml.replace('w:h="3900"', f'w:h="{height}"')
        if columns == 1:
            xml = xml.replace(old_columns, '<w:cols w:space="720"/>')
        if line is not None:
            spacings = list(re.finditer(r'<w:spacing w:before="160" w:after="200"/>', xml))
            if len(spacings) != 3:
                raise ValueError(f'Expected the closing paragraph in {seed}')
            close = spacings[-1].end() - 2
            xml = xml[:close] + f' w:line="{line}" w:lineRule="auto"' + xml[close:]
        parts['word/document.xml'] = xml.encode()
        if compatibility is not None:
            settings = parts['word/settings.xml'].decode()
            settings, count = re.subn(r'(<w:compatSetting w:name="compatibilityMode"[^>]* w:val=)"14"',
                                      lambda match: f'{match[1]}"{compatibility}"', settings)
            if count != 1:
                raise ValueError(f'Expected the original compatibility mode in {seed}')
            parts['word/settings.xml'] = settings.encode()
        write(output / f'{name}.docx', parts)
        yield name


def close_narrow_terminal_paper_tie_variants():
    yield from close_narrow_column_origin_variants((1006,), suffix='terminal-origin')


def pdf_paper_tie_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    heights = (3486, 3498, 3510, 3522, 3534, 3546, 3558, 3570, 3990, 4002, 4014, 4026,
               5994, 6006, 8010, 10002, 11910, 12234, 12246, 15834, 15846, 16830, 16842, 16854)
    widths = (11886, 11898, 11910, 11922, 11934, 11946, 11958, 11970, 12222, 12234, 12246, 12258,
              12270, 12282, 14394, 14406, 16842, 16854, 16866, 17010, 17202, 18006, 19602, 20010)
    for width, height in zip(widths, heights, strict=True):
        yield seed, f'{PREFIX}pdf-paper-tie-w{width}-h{height}', width, height


def generate_pdf_paper_ties(output, fixtures=FIXTURES):
    for seed, name, width, height in pdf_paper_tie_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        original = '<w:pgSz w:w="12240" w:h="3900"/>'
        if xml.count(original) != 1:
            raise ValueError(f'Expected the original paper bounds in {seed}')
        xml = xml.replace(original, f'<w:pgSz w:w="{width}" w:h="{height}"/>')
        body = re.search(r'(<w:body>)(<w:p\b.*?</w:p>).*?(<w:sectPr\b.*?</w:sectPr>)(</w:body>)',
                         xml, re.S)
        if body is None or 'Reference before' not in body[2]:
            raise ValueError(f'Expected the original paper probe text in {seed}')
        xml = xml[:body.start()] + ''.join(body.groups()) + xml[body.end():]
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def unbordered_fit_variants():
    for kind, heights in (
        ('after-box', (5142, 5166, 5190, 5214, 5238)),
        ('plain', (3790, 3802, 3814, 3826, 3838, 3850, 3862)),
    ):
        for height, line in product(heights, (240, 276, 360)):
            yield (f'{PREFIX}hairline-join-close-side-double-size8-space0-column',
                   f'{PREFIX}auto-unbordered-fit-{kind}-paper{height}-line{line}', kind, height, line, 1)


def kept_auto_border_fit_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    for height, line in product((4002, 4014, 4026, 4038, 4050), (240, 276, 360)):
        name = f'{PREFIX}auto-unbordered-fit-after-box-paper{height}-line{line}'
        yield seed, name, 'after-box', height, line, 2


def generate_unbordered_fit_cases(output, fixtures=FIXTURES, *, variants=unbordered_fit_variants):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {member: archive.read(member) for member in archive.namelist()}
    source = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
    before, after = paragraphs[0], paragraphs[-1]
    if 'Reference before' not in before[0] or 'Reference after' not in after[0]:
        raise ValueError(f'Expected the original sample paragraphs in {seed}')
    for _, name, kind, height, line, columns in variants():
        spacing = f'<w:spacing w:line="{line}" w:lineRule="auto"/>'
        last = after[0].replace('<w:pPr></w:pPr>', f'<w:pPr>{spacing}</w:pPr>')
        if kind == 'plain':
            prefix = ''.join(before[0].replace('Reference before', f'Plain paragraph {i}') for i in range(1, 4))
            xml = source[:before.start()] + prefix + last + source[after.end():]
        else:
            xml = source[:after.start()] + last + source[after.end():]
        if columns == 1:
            xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        else:
            xml = xml.replace('w:w="12240"', 'w:w="12258"')
        parts = original.copy()
        parts['word/document.xml'] = xml.replace('w:h="3900"', f'w:h="{height}"').encode()
        write(output / f'{name}.docx', parts)
        yield name


def legacy_bar_flow_variants():
    for size, padding, place in product((4, 8, 16), (0, 4), ('column', 'page')):
        seed = f'{PREFIX}hairline-join-close-side-double-size8-space{padding}-column'
        yield seed, f'{seed}-bar-size{size}-{place}', size, place


def generate_legacy_bar_flow(output, fixtures=FIXTURES):
    for seed, name, size, place in legacy_bar_flow_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        bar = f'<w:bar w:val="dashSmallGap" w:sz="{size}" w:space="4" w:color="C060C0"/>'
        xml = xml.replace('</w:pBdr>', bar + '</w:pBdr>')
        if place == 'page':
            xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def legacy_bar_box_variants(mirrored=False):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    for style, border in product(('single', 'dashSmallGap'), ('bar', 'box', 'mixed')):
        name = f'{PREFIX}bar-{border}-{style.lower()}-mirror{int(mirrored)}'
        yield seed, name, style, border


def generate_legacy_bar_boxes(output, fixtures=FIXTURES, *, mirrored=False):
    for seed, name, style, border in legacy_bar_box_variants(mirrored):
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        bar = f'<w:bar w:val="{style}" w:sz="8" w:space="4" w:color="C060C0"/>'
        if border == 'bar':
            xml = re.sub(r'<w:pBdr>.*?</w:pBdr>', f'<w:pBdr>{bar}</w:pBdr>', xml)
        elif border == 'box':
            xml = xml.replace('</w:pBdr>', bar + '</w:pBdr>')
        else:
            bars = iter((bar, bar.replace('C060C0', 'C061C0'), ''))
            xml = re.sub(r'</w:pBdr>', lambda _: next(bars) + '</w:pBdr>', xml)
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        parts['word/document.xml'] = xml.replace('w:right="1152"', 'w:right="1320"').encode()
        if mirrored:
            settings = parts['word/settings.xml'].decode()
            parts['word/settings.xml'] = settings.replace(
                '<w:proofState', '<w:mirrorMargins/><w:proofState').encode()
        write(output / f'{name}.docx', parts)
        yield name


def single_column_mirror_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    for height, right, kind in product((2450, 2600), (960, 1320), ('separate', 'hard', 'explicit')):
        single = height == 2600 and kind == 'hard'
        suffix = '-single' if single else ''
        name = f'{PREFIX}single-column-mirror-{kind}{suffix}-h{height}-right{right}'
        yield seed, name, height, right, kind, single


def generate_single_column_mirrors(
    output, fixtures=FIXTURES, *, variants=single_column_mirror_variants, page_start=None,
):
    for seed, name, height, right, kind, single in variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        source = parts['word/document.xml'].decode()
        paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
        run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
        labels = [run.replace('Reference before', f'Mirror line {i}') for i in range(1, 6)]
        line = ' w:line="240" w:lineRule="auto"' if single else ''
        properties = f'<w:pPr><w:widowControl w:val="0"/><w:spacing w:after="0"{line}/></w:pPr>'
        if kind == 'separate':
            body = ''.join(f'<w:p>{properties}{label}</w:p>' for label in labels)
        else:
            line_break = '<w:r><w:br/></w:r>' if kind == 'hard' else '<w:r><w:br w:type="page"/></w:r>'
            body = f'<w:p>{properties}{line_break.join(labels)}</w:p>'
        xml = source[:paragraphs[0].start()] + body + source[paragraphs[-1].end():]
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        xml = xml.replace('w:h="3900"', f'w:h="{height}"').replace('w:right="1152"', f'w:right="{right}"')
        if page_start is not None:
            xml = xml.replace('<w:cols', f'<w:pgNumType w:start="{page_start}"/><w:cols')
        parts['word/document.xml'] = xml.encode()
        settings = parts['word/settings.xml'].decode()
        parts['word/settings.xml'] = settings.replace(
            '<w:proofState', '<w:mirrorMargins/><w:proofState').encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_close_divider_spacing(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_columns(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_origins(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_origins(FIXTURES, variants=close_side_column_origin_variants):
        print(fixture)
    for fixture in generate_close_side_exact_lines(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_exact_lines(FIXTURES, variants=close_resumed_pdf_variants):
        print(fixture)
    for fixture in generate_close_box_foot(FIXTURES):
        print(fixture)
    for fixture in generate_close_leading_pdf(FIXTURES):
        print(fixture)
    for fixture in generate_close_box_minimum(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_footer_thresholds(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_footer_thresholds(FIXTURES, variants=close_side_footer_boundary_variants):
        print(fixture)
    for fixture in generate_close_side_compounds(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_column_pages(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_dashed_dividers(FIXTURES):
        print(fixture)
    for fixture in generate_close_side_divider_paddings(FIXTURES):
        print(fixture)
    for fixture in generate_close_leading_tails(FIXTURES):
        print(fixture)
    for fixture in generate_close_closing_tails(FIXTURES):
        print(fixture)
    for fixture in generate_close_tail_width_controls(FIXTURES):
        print(fixture)
    for fixture in generate_close_interior_tile_origins(FIXTURES):
        print(fixture)
    for fixture in generate_close_leading_width_controls(FIXTURES):
        print(fixture)
    for fixture in generate_close_auto_column_fit(FIXTURES):
        print(fixture)
    for fixture in generate_close_narrow_columns(FIXTURES):
        print(fixture)
    for fixture in generate_close_mask_sampling_cases(FIXTURES):
        print(fixture)
    for variants in (close_auto_stroke_fit_variants, close_auto_leading_fit_variants):
        for fixture in generate_close_auto_fit_controls(FIXTURES, variants()):
            print(fixture)
    for fixture in generate_close_narrow_columns(FIXTURES, variants=close_narrow_column_origin_variants):
        print(fixture)
    for fixture in generate_close_narrow_columns(FIXTURES, variants=close_narrow_terminal_phase_variants):
        print(fixture)
    for fixture in generate_pdf_paper_ties(FIXTURES):
        print(fixture)
    for fixture in generate_close_narrow_columns(FIXTURES, variants=close_narrow_terminal_paper_tie_variants):
        print(fixture)
    for fixture in generate_unbordered_fit_cases(FIXTURES):
        print(fixture)
    for fixture in generate_close_auto_fit_controls(FIXTURES, close_auto_compat15_fit_variants(), compatibility=15):
        print(fixture)
    for fixture in generate_unbordered_fit_cases(FIXTURES, variants=kept_auto_border_fit_variants):
        print(fixture)
    for generate in (generate_legacy_bar_flow, generate_legacy_bar_boxes):
        for fixture in generate(FIXTURES):
            print(fixture)
    for fixture in generate_legacy_bar_boxes(FIXTURES, mirrored=True):
        print(fixture)
    for fixture in generate_single_column_mirrors(FIXTURES):
        print(fixture)
