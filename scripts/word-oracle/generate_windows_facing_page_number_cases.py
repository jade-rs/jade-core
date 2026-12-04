"""Generate facing pages whose section numbers change their handedness."""

from functools import partial
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_close_dash_flow_cases import generate_single_column_mirrors, single_column_mirror_variants
from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def numbered_mirror_variants(start):
    for seed, name, height, right, kind, single in single_column_mirror_variants():
        if height == 2450:
            yield seed, f'{name}-start{start}', height, right, kind, single


def facing_section_variants():
    for initial, restart in product((1, 2), (0, 1, 2, 3)):
        name = f'{PREFIX}mirror-section-start{initial}-restart{restart}'
        yield name, initial, restart, True, False
        for even_odd in (0, 1):
            yield f'{name}-evenodd{even_odd}', initial, restart, False, bool(even_odd)


def facing_page_number_names():
    for start in (1, 2, 4):
        yield from (case[1] for case in numbered_mirror_variants(start))
    yield from (case[0] for case in facing_section_variants())


def generate_facing_page_numbers(output, fixtures=FIXTURES):
    for start in (1, 2, 4):
        yield from generate_single_column_mirrors(
            output, fixtures, variants=partial(numbered_mirror_variants, start), page_start=start,
        )
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {key: archive.read(key) for key in archive.namelist()}
    source = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
    run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
    properties = ('<w:pBdr><w:left w:val="single" w:sz="8" w:space="4" w:color="548235"/>'
                  '<w:right w:val="double" w:sz="8" w:space="7" w:color="7030A0"/></w:pBdr>'
                  '<w:spacing w:after="0"/>')
    settings_source = original['word/settings.xml'].decode()
    for name, initial, restart, mirror, even_odd in facing_section_variants():
        first_section = (
            '<w:sectPr><w:type w:val="nextPage"/><w:pgSz w:w="12240" w:h="3900"/>'
            '<w:pgMar w:top="1152" w:right="1320" w:bottom="1152" w:left="1152" '
            'w:header="360" w:footer="360" w:gutter="0"/>'
            f'<w:pgNumType w:start="{initial}"/><w:cols w:space="720"/></w:sectPr>'
        )
        break_before = '<w:pageBreakBefore/>'
        body = []
        for i in range(1, 5):
            lead = break_before if i > 2 else ''
            section = first_section if i == 1 else ''
            label = run.replace('Reference before', f'Facing page {i}')
            body.append(f'<w:p><w:pPr>{lead}{properties}{section}</w:pPr>{label}</w:p>')
        xml = source[:paragraphs[0].start()] + ''.join(body) + source[paragraphs[-1].end():]
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        xml = xml.replace('w:right="1152"', 'w:right="1320"')
        if restart:
            last_columns = xml.rindex('<w:cols')
            xml = xml[:last_columns] + f'<w:pgNumType w:start="{restart}"/>' + xml[last_columns:]
        settings = settings_source
        if mirror:
            settings = settings.replace('<w:proofState', '<w:mirrorMargins/><w:proofState')
        if even_odd:
            settings = settings.replace('<w:characterSpacingControl',
                                        '<w:evenAndOddHeaders/><w:characterSpacingControl')
        parts = original.copy()
        parts['word/document.xml'] = xml.encode()
        parts['word/settings.xml'] = settings.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_facing_page_numbers(FIXTURES):
        print(fixture)
