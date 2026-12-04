"""Generate line-relative picture fixtures in a paragraph split by a page break."""
from itertools import product
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write


def page_split_picture_variants():
    for layer, align, line in product(('front', 'behind'), ('top', 'center', 'bottom'), (1, 2)):
        yield (f'word-windows-edge-page-split-picture-{layer}-{align}-line{line}',
               f'word-windows-edge-text-relative-picture-line-{align}-line{line}-height18',
               layer)


def generate_page_split_pictures(output, fixtures=FIXTURES):
    for name, seed, layer in page_split_picture_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml']
        assert xml.count(b'<w:br/>') == 1
        xml = xml.replace(b'<w:br/>', b'<w:br w:type="page"/>')
        if layer == 'behind':
            assert xml.count(b'behindDoc="0"') == 1
            xml = xml.replace(b'behindDoc="0"', b'behindDoc="1"')
        parts['word/document.xml'] = xml
        write(output / f'{name}.docx', parts)
        yield name
