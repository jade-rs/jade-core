from itertools import product

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_script_cases import write

CHOICES = ('supported', 'fallback', 'ordered', 'empty', 'nested', 'namespace')


def alternate(name):
    fallback = '<mc:Fallback><w:r><w:t>Fallback text</w:t></w:r></mc:Fallback>'
    supported = '<mc:Choice Requires="w14"><w:r><w:t>Preferred text</w:t></w:r></mc:Choice>'
    unsupported = '<mc:Choice Requires="other"><w:r><w:t>Unsupported text</w:t></w:r></mc:Choice>'
    cases = {
        'supported': supported,
        'fallback': unsupported,
        'ordered': unsupported + supported + '<mc:Choice Requires="w14"><w:r><w:t>Later text</w:t></w:r></mc:Choice>',
        'empty': '<mc:Choice Requires="w14"/>',
        'nested': ('<mc:Choice Requires="w14"><mc:AlternateContent>'
                   + unsupported + fallback + '</mc:AlternateContent></mc:Choice>'),
        'namespace': ('<mc:Choice xmlns:recognized="http://schemas.microsoft.com/office/word/2010/wordml" '
                      'Requires="recognized"><w:r><w:t>Scoped text</w:t></w:r></mc:Choice>'),
    }
    return '<mc:AlternateContent xmlns:other="urn:jade-test-unsupported">' + cases[name] + fallback + '</mc:AlternateContent>'


def alternate_variants():
    for choice in CHOICES:
        yield f'word-windows-paragraph-alternate-{choice}', choice


def make_alternates(output, fixtures=FIXTURES):
    seed = 'word-windows-text-single-align-baseline'
    for name, choice in alternate_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first = xml.index('Small letters')
        start = xml.rindex('<w:p>', 0, first)
        end = xml.index('</w:p>', first)
        paragraph = ('<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
                     '<w:r><w:t xml:space="preserve">Before </w:t></w:r>'
                     + alternate(choice)
                     + '<w:r><w:t xml:space="preserve"> After</w:t></w:r>')
        parts['word/document.xml'] = (xml[:start] + paragraph + xml[end:]).encode()
        write(output / (name + '.docx'), parts)
        yield name


def monospace_variants():
    samples = (
        ('punctuation', '漢×漢÷漢±漢°漢§漢¶漢'),
        ('math', '漢∀漢∈漢≒漢≡漢∫漢√漢'),
        ('symbols', '漢①漢→漢┐漢■漢★漢♪漢'),
    )
    for (alias, family), (category, content) in product(
        (('mincho', 'ＭＳ 明朝'), ('gothic', 'ＭＳ ゴシック')), samples,
    ):
        yield f'word-windows-ms-{alias}-fullwidth-{category}', family, content


def make_monospace(output, fixtures=FIXTURES):
    seed = 'word-windows-text-single-align-baseline'
    for name, family, content in monospace_variants():
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        first = xml.index('Small letters')
        start = xml.rindex('<w:p>', 0, first)
        end = xml.index('</w:p>', first)
        paragraph = ('<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
                     f'<w:r><w:rPr><w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}" w:hint="eastAsia"/>'
                     f'<w:sz w:val="28"/><w:lang w:eastAsia="ja-JP"/></w:rPr><w:t>{content}</w:t></w:r>')
        parts['word/document.xml'] = (xml[:start] + paragraph + xml[end:]).encode()
        write(output / (name + '.docx'), parts)
        yield name


def run_alternate_variants():
    for choice in CHOICES:
        yield f'word-windows-run-alternate-{choice}', choice


def generate_run_alternates(output, fixtures=FIXTURES):
    seed='word-windows-text-single-align-baseline'
    for name, choice in run_alternate_variants():
        parts=read_seed(fixtures,seed)
        xml=parts['word/document.xml'].decode()
        start=xml.rindex('<w:p>',0,xml.index('Small letters'))
        end=xml.index('</w:p>',start)
        characters=alternate(choice).replace('<w:r><w:t>','<w:t>').replace('</w:t></w:r>','</w:t>')
        paragraph=('<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
                   '<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">Before </w:t>'
                   +characters+'<w:t xml:space="preserve"> After</w:t></w:r>')
        parts['word/document.xml']=(xml[:start]+paragraph+xml[end:]).encode()
        write(output/(name+'.docx'),parts)
        yield name
