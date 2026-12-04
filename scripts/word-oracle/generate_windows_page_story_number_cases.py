"""Generate page stories with numbered first pages and section restarts."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def page_story_number_variants():
    for start, even_odd, title in product((1, 2, 4, 5), (0, 1), (0, 1)):
        name = f'{PREFIX}numbered-page-stories-start{start}-evenodd{even_odd}-title{title}'
        yield name, start, even_odd, title, None
    for start, restart, title in product((1, 2), (0, 1, 2), (0, 1)):
        name = f'{PREFIX}section-page-stories-start{start}-restart{restart}-title{title}'
        yield name, start, 1, title, restart


def generate_page_story_numbers(output, fixtures=FIXTURES):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {name: archive.read(name) for name in archive.namelist()}
    source = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
    run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
    office = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
    w = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
    original_settings = original['word/settings.xml'].decode()
    for name, start, even_odd, title, restart in page_story_number_variants():
        parts = original.copy()
        rels = parts['word/_rels/document.xml.rels'].decode()
        types = parts['[Content_Types].xml'].decode()
        references = []
        for role, tag in (('header', 'hdr'), ('footer', 'ftr')):
            for index, variant in enumerate(('default', 'even', 'first'), 1):
                rid = f'rIdJade{role.title()}{index}'
                filename = f'jade-{role}-{variant}.xml'
                references.append(f'<w:{role}Reference w:type="{variant}" r:id="{rid}"/>')
                rel = f'<Relationship Id="{rid}" Type="{office}/{role}" Target="{filename}"/>'
                rels = rels.replace('</Relationships>', rel + '</Relationships>')
                content_type = f'application/vnd.openxmlformats-officedocument.wordprocessingml.{role}+xml'
                types = types.replace('</Types>',
                                      f'<Override PartName="/word/{filename}" ContentType="{content_type}"/></Types>')
                label = run.replace('Reference before', f'{role.title()} {variant} story')
                parts[f'word/{filename}'] = (
                    '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
                    f'<w:{tag} xmlns:w="{w}"><w:p><w:pPr><w:spacing w:after="0"/></w:pPr>'
                    f'{label}</w:p></w:{tag}>'
                ).encode()
        parts['word/_rels/document.xml.rels'] = rels.encode()
        parts['[Content_Types].xml'] = types.encode()
        body = []
        for index in range(1, 5):
            page_break = '<w:pageBreakBefore/>' if index > 1 else ''
            label = run.replace('Reference before', f'Body page {index}')
            body.append(f'<w:p><w:pPr>{page_break}<w:spacing w:after="0"/></w:pPr>{label}</w:p>')
        if restart is not None:
            first_section = (
                f'<w:sectPr>{"".join(references)}<w:type w:val="nextPage"/>'
                '<w:pgSz w:w="12240" w:h="5000"/><w:pgMar w:top="1008" w:right="1152" w:bottom="1008" '
                'w:left="1152" w:header="480" w:footer="480" w:gutter="0"/>'
                f'<w:pgNumType w:start="{start}"/><w:cols w:space="720"/></w:sectPr>'
            )
            body[1] = body[1].replace('</w:pPr>', first_section + '</w:pPr>')
            body[2] = body[2].replace('<w:pageBreakBefore/>', '')
        xml = source[:paragraphs[0].start()] + ''.join(body) + source[paragraphs[-1].end():]
        if restart is None:
            xml = re.sub(r'(<w:sectPr\b[^>]*>)', lambda match: match[1] + ''.join(references), xml, count=1)
        final_start = start if restart is None else restart
        number = f'<w:pgNumType w:start="{final_start}"/>' if final_start else ''
        first = '<w:titlePg/>' if title else ''
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', number + '<w:cols w:space="720"/>' + first)
        xml = xml.replace('w:h="3900"', 'w:h="5000"').replace('w:header="720"', 'w:header="480"')
        parts['word/document.xml'] = xml.replace('w:footer="720"', 'w:footer="480"').encode()
        settings = original_settings
        if even_odd:
            settings = settings.replace('<w:characterSpacingControl',
                                        '<w:evenAndOddHeaders/><w:characterSpacingControl')
        parts['word/settings.xml'] = settings.encode()
        write(output / f'{name}.docx', parts)
        yield name


def zero_page_story_variants():
    for even_odd, title in product((0, 1), repeat=2):
        suffix = f'evenodd{even_odd}-title{title}'
        yield (f'{PREFIX}numbered-page-stories-zero-start0-{suffix}',
               f'{PREFIX}numbered-page-stories-start2-{suffix}', False)
    for start, title in product((1, 2), (0, 1)):
        suffix = f'start{start}-restart0-title{title}'
        yield f'{PREFIX}section-page-zero-{suffix}', f'{PREFIX}section-page-stories-{suffix}', True


def generate_zero_page_stories(output, fixtures=FIXTURES):
    for name, seed, section_restart in zero_page_story_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        if section_restart:
            start = xml.rindex('<w:cols')
            xml = xml[:start] + '<w:pgNumType w:start="0"/>' + xml[start:]
        else:
            xml = xml.replace('<w:pgNumType w:start="2"/>', '<w:pgNumType w:start="0"/>')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_page_story_numbers(FIXTURES):
        print(fixture)
    for fixture in generate_zero_page_stories(FIXTURES):
        print(fixture)
