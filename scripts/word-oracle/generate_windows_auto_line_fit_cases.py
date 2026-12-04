"""Generate Windows Word automatic line pitch cases beside the page foot."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_close_dash_flow_cases import generate_single_column_mirrors
from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_script_cases import write


def automatic_line_fit_variants():
    for height, line in product((2540, 2560, 2580, 2600, 2620), (240, 276, 360)):
        yield f'{PREFIX}hard-line-fit-h{height}-line{line}', height, line, 'hard', 5, False
    for height in (2680, 2700, 2720, 2760, 2820):
        yield f'{PREFIX}hard-line-fit-more-h{height}-line360', height, 360, 'hard', 5, False
    for height, line in product((2560, 2580, 2600, 2620, 2700, 2720, 2760), (240, 276, 360)):
        yield f'{PREFIX}soft-line-fit-h{height}-line{line}', height, line, 'soft', 5, False
    for height, line, count in product((2580, 2600, 2620, 2700), (276, 360), (5, 6)):
        name = f'{PREFIX}hard-line-fit-widow-h{height}-line{line}-count{count}'
        yield name, height, line, 'hard', count, True


def mirror_fit_variants():
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    for right in (960, 1320):
        yield seed, f'{PREFIX}single-column-mirror-hard-h2600-right{right}', 2600, right, 'hard', False


def automatic_line_fit_names():
    yield from (case[0] for case in automatic_line_fit_variants())
    yield from (case[1] for case in mirror_fit_variants())


def generate_automatic_line_fit(output, fixtures=FIXTURES):
    seed = f'{PREFIX}hairline-join-close-side-double-size8-space0-column'
    with ZipFile(fixtures / f'{seed}.docx') as archive:
        original = {key: archive.read(key) for key in archive.namelist()}
    source = original['word/document.xml'].decode()
    paragraphs = list(re.finditer(r'<w:p\b.*?</w:p>', source, re.S))
    run = re.search(r'<w:r>.*?</w:r>', paragraphs[0][0])[0]
    for name, height, line, kind, count, widow in automatic_line_fit_variants():
        labels = [f'Mirror line {i}' for i in range(1, count + 1)]
        properties = (f'<w:widowControl w:val="{int(widow)}"/>'
                      f'<w:spacing w:after="0" w:line="{line}" w:lineRule="auto"/>')
        if kind == 'soft':
            label_text = ' '.join(label.replace(' ', '\u00a0') for label in labels)
            runs = run.replace('Reference before', label_text)
            properties += '<w:ind w:right="8100"/>'
        else:
            runs = '<w:r><w:br/></w:r>'.join(run.replace('Reference before', label) for label in labels)
        body = f'<w:p><w:pPr>{properties}</w:pPr>{runs}</w:p>'
        xml = source[:paragraphs[0].start()] + body + source[paragraphs[-1].end():]
        xml = xml.replace('<w:cols w:space="720" w:num="2"/>', '<w:cols w:space="720"/>')
        parts = original.copy()
        parts['word/document.xml'] = xml.replace('w:h="3900"', f'w:h="{height}"').replace(
            'w:right="1152"', 'w:right="1320"').encode()
        write(output / f'{name}.docx', parts)
        yield name
    yield from generate_single_column_mirrors(output, fixtures, variants=mirror_fit_variants)


if __name__ == '__main__':
    for fixture in generate_automatic_line_fit(FIXTURES):
        print(fixture)
