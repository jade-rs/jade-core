"""Generate paragraphs that cross pages with and without facing indents."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def mirrored_indent_variants():
    for start, margin, mirror, flow in product(
        (0, 1, 2), (0, 1), (0, 1), ('separate', 'inline', 'natural', 'tabs'),
    ):
        if start == 0 and flow in ('natural', 'tabs'):
            continue
        name = f'{PREFIX}mirrored-indent-{flow}-start{start}-margin{margin}-mirror{mirror}'
        yield name, start, margin, mirror, flow
    for start, mirror, flow in product((1, 2), (0, 1), ('leading', 'first-line')):
        name = f'{PREFIX}mirrored-indent-{flow}-start{start}-margin1-mirror{mirror}'
        yield name, start, 1, mirror, flow


def generate_mirrored_indents(output, fixtures=FIXTURES):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {key: archive.read(key) for key in archive.namelist()}
    xml = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', xml, re.S))
    run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
    for name, start, margin, mirror, flow in mirrored_indent_variants():
        props = '<w:spacing w:after="0"/><w:ind w:left="360" w:right="1200"/>'
        if flow in ('leading', 'first-line'):
            props = props.replace('w:right="1200"/>', 'w:right="1200" w:firstLine="240"/>')
        if mirror:
            props += '<w:mirrorIndents/>'
        if flow in ('natural', 'tabs'):
            props = '<w:widowControl w:val="0"/>' + props
        if flow == 'tabs':
            props = props.replace('<w:spacing ', '<w:tabs><w:tab w:val="left" w:pos="2160"/></w:tabs><w:spacing ')
            labels = [
                run.replace('Reference before', f'Facing indent line {i}</w:t><w:tab/><w:t>Tab {i}')
                for i in range(1, 5)
            ]
        elif flow == 'natural':
            labels = [run.replace('Reference before', f'Facing indent line {i:02}') for i in range(1, 37)]
        else:
            labels = [run.replace('Reference before', f'Facing indent line {i}') for i in range(1, 5)]
        if flow == 'separate':
            br = '<w:pageBreakBefore/>'
            body = ''.join(
                f'<w:p><w:pPr>{br if i else ""}{props}</w:pPr>{label}</w:p>'
                for i, label in enumerate(labels)
            )
        else:
            br = '<w:r><w:br/></w:r>' if flow == 'natural' else '<w:r><w:br w:type="page"/></w:r>'
            leading = br if flow == 'leading' else ''
            body = f'<w:p><w:pPr>{props}</w:pPr>{leading}{br.join(labels)}</w:p>'
        result = xml[:paragraphs[0].start()] + body + xml[paragraphs[-1].end():]
        result = result.replace(
            '<w:cols w:space="720" w:num="2"/>',
            f'<w:pgNumType w:start="{start}"/><w:cols w:space="720"/>',
        )
        parts = original.copy()
        parts['word/document.xml'] = result.replace('w:right="1152"', 'w:right="1320"').encode()
        if margin:
            parts['word/settings.xml'] = parts['word/settings.xml'].replace(
                b'<w:proofState', b'<w:mirrorMargins/><w:proofState',
            )
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for name in generate_mirrored_indents(FIXTURES):
        print(name)
