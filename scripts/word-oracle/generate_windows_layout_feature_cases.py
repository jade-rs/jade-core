"""Build deterministic page-layout feature probes for Windows Word comparisons.

Every document uses fonts that ship with Windows (Times New Roman, Arial,
Courier New), so the Print Layout comparison runs without Office fonts.
"""
import argparse
from pathlib import Path
from xml.sax.saxutils import escape
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[2]
PREFIX = 'word-windows-feature-'
W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/'
CONTENT = 'application/vnd.openxmlformats-officedocument.wordprocessingml.'
WORDS = ('alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi '
         'omicron pi rho sigma tau upsilon phi chi psi omega').split()
LETTER = '<w:pgSz w:w="12240" w:h="15840"/>'
MARGINS = '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>'


def words(count, seed=0):
    return ' '.join(WORDS[(seed + index * 7) % len(WORDS)] for index in range(count))


def run(text, properties=''):
    properties = f'<w:rPr>{properties}</w:rPr>' if properties else ''
    return f'<w:r>{properties}<w:t xml:space="preserve">{escape(text)}</w:t></w:r>'


def para(content, properties=''):
    if not content.startswith('<'):
        content = run(content)
    properties = f'<w:pPr>{properties}</w:pPr>' if properties else ''
    return f'<w:p>{properties}{content}</w:p>'


def lines(count, label='Line', properties='', start=1):
    return ''.join(para(f'{label} {index:03d}', properties) for index in range(start, start + count))


def field(instruction):
    return f'<w:fldSimple w:instr=" {instruction} "><w:r><w:t>1</w:t></w:r></w:fldSimple>'


def section(properties='', size=LETTER, margins=MARGINS, references=''):
    # The schema places the section type before the page size.
    kind = ''
    if properties.startswith('<w:type '):
        end = properties.index('/>') + 2
        kind, properties = properties[:end], properties[end:]
    return f'<w:sectPr>{references}{kind}{size}{margins}{properties}</w:sectPr>'


def section_break(properties='', **options):
    return f'<w:p><w:pPr>{section(properties, **options)}</w:pPr></w:p>'


def package(body, final_section=None, *, settings='<w:defaultTabStop w:val="720"/>', stories=None,
            numbering=None, styles=''):
    """Return the parts of one document. `stories` maps a relationship id to
    (kind, paragraphs) for header and footer parts."""
    stories = stories or {}
    overrides = [('document', 'document.main'), ('styles', 'styles'), ('settings', 'settings')]
    relationships = [('rIdStyles', 'styles', 'styles'), ('rIdSettings', 'settings', 'settings')]
    parts = {}
    if numbering is not None:
        overrides.append(('numbering', 'numbering'))
        relationships.append(('rIdNumbering', 'numbering', 'numbering'))
        parts['word/numbering.xml'] = f'<w:numbering xmlns:w="{W}">{numbering}</w:numbering>'
    for key, (kind, content) in stories.items():
        tag = 'hdr' if kind == 'header' else 'ftr'
        overrides.append((key, kind))
        relationships.append((key, kind, key))
        parts[f'word/{key}.xml'] = f'<w:{tag} xmlns:w="{W}" xmlns:r="{R}">{content}</w:{tag}>'
    parts.update({
        '[Content_Types].xml': (
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            + ''.join(f'<Override PartName="/word/{part}.xml" ContentType="{CONTENT}{kind}+xml"/>'
                      for part, kind in overrides) + '</Types>'),
        '_rels/.rels': (
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            f'<Relationship Id="rId1" Type="{REL}officeDocument" Target="word/document.xml"/></Relationships>'),
        'word/_rels/document.xml.rels': (
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            + ''.join(f'<Relationship Id="{key}" Type="{REL}{kind}" Target="{target}.xml"/>'
                      for key, kind, target in relationships) + '</Relationships>'),
        'word/styles.xml': (
            f'<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr>'
            '<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="Times New Roman" w:cs="Times New Roman"/>'
            '<w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/>'
            '</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr>'
            '<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:pPrDefault>'
            '</w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal">'
            f'<w:name w:val="Normal"/></w:style>{styles}</w:styles>'),
        'word/settings.xml': (
            f'<w:settings xmlns:w="{W}">{settings}<w:compat><w:compatSetting w:name="compatibilityMode" '
            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>'),
        'word/document.xml': (
            f'<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}'
            f'{section() if final_section is None else final_section}</w:body></w:document>'),
    })
    return parts


def reference(kind, key, which='default'):
    return f'<w:{kind}Reference w:type="{which}" r:id="{key}"/>'


def page_setup_cases():
    def margins(**changes):
        values = dict(top=1440, right=1440, bottom=1440, left=1440, header=720, footer=720, gutter=0)
        values.update(changes)
        return '<w:pgMar ' + ' '.join(f'w:{key}="{value}"' for key, value in values.items()) + '/>'

    body = lines(60) + para(words(120))
    yield 'landscape', package(body, section(size='<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>'))
    yield 'a5', package(body, section(size='<w:pgSz w:w="8391" w:h="11906"/>'))
    yield 'gutter-left', package(body, section(margins=margins(gutter=720)))
    yield 'gutter-top', package(body, section(margins=margins(gutter=720)), settings='<w:gutterAtTop/><w:defaultTabStop w:val="720"/>')
    long = lines(100) + para(words(120))
    yield 'mirror-margins', package(long, section(margins=margins(left=2160, right=720)),
                                    settings='<w:mirrorMargins/><w:defaultTabStop w:val="720"/>')
    yield 'mirror-gutter', package(long, section(margins=margins(left=2160, right=720, gutter=720)),
                                   settings='<w:mirrorMargins/><w:defaultTabStop w:val="720"/>')
    short = lines(5) + para(words(60))
    for align in ('center', 'bottom', 'both'):
        yield f'valign-{align}', package(short, section(f'<w:vAlign w:val="{align}"/>'))
    yield 'valign-center-two-pages', package(lines(50), section('<w:vAlign w:val="center"/>'))
    tall = {'header1': ('header', lines(8, 'Header')), 'footer1': ('footer', lines(8, 'Footer'))}
    yield 'header-tall', package(body, section(references=reference('header', 'header1')),
                                 stories={'header1': tall['header1']})
    yield 'footer-tall', package(body, section(references=reference('footer', 'footer1')),
                                 stories={'footer1': tall['footer1']})
    yield 'header-footer-tall', package(
        body, section(references=reference('header', 'header1') + reference('footer', 'footer1')),
        stories=tall)
    yield 'header-fixed-top', package(body, section(margins=margins(top=-1440),
                                                    references=reference('header', 'header1')),
                                      stories={'header1': tall['header1']})
    yield 'footer-fixed-bottom', package(body, section(margins=margins(bottom=-1440),
                                                       references=reference('footer', 'footer1')),
                                         stories={'footer1': tall['footer1']})
    one = {'header1': ('header', lines(1, 'Header')), 'footer1': ('footer', lines(1, 'Footer'))}
    yield 'header-distance-large', package(
        body, section(margins=margins(header=2160, footer=2160),
                      references=reference('header', 'header1') + reference('footer', 'footer1')),
        stories=one)


def section_break_cases():
    two_pages = lines(3, 'First') + para('<w:r><w:br w:type="page"/></w:r>' + run('First after break'))
    for kind in ('evenPage', 'oddPage', 'nextPage', 'continuous'):
        body = two_pages + section_break() + lines(3, 'Second')
        yield f'type-{kind.lower()}', package(body, section(f'<w:type w:val="{kind}"/>'))
    for kind in ('evenPage', 'oddPage'):
        body = lines(3, 'First') + section_break() + lines(3, 'Second')
        yield f'type-{kind.lower()}-after-one-page', package(body, section(f'<w:type w:val="{kind}"/>'))
    two = '<w:cols w:num="2" w:space="720"/>'
    body = (lines(5, 'Lead') + section_break() + lines(41, 'Column')
            + section_break('<w:type w:val="continuous"/>' + two) + lines(5, 'Tail'))
    yield 'continuous-columns-balanced', package(body, section('<w:type w:val="continuous"/>'))
    body = (lines(5, 'Lead') + section_break() + lines(120, 'Column')
            + section_break('<w:type w:val="continuous"/>' + two) + lines(5, 'Tail'))
    yield 'continuous-columns-overflow', package(body, section('<w:type w:val="continuous"/>'))
    body = (lines(10, 'Left') + section_break(two) + lines(10, 'Right'))
    yield 'next-column', package(body, section('<w:type w:val="nextColumn"/>' + two))
    wide = '<w:pgMar w:top="1440" w:right="2880" w:bottom="1440" w:left="2880" w:header="720" w:footer="720" w:gutter="0"/>'
    body = para(words(80)) + section_break() + para(words(80, 3))
    yield 'continuous-margins', package(body, section('<w:type w:val="continuous"/>', margins=wide))
    yield 'next-page-margins', package(body, section('<w:type w:val="nextPage"/>', margins=wide))
    page = para(run('Page ') + field('PAGE') + run(' section ') + field('SECTIONPAGES'),
                '<w:jc w:val="center"/>')
    stories = {'footer1': ('footer', page), 'footer2': ('footer', para('First footer'))}
    refs = reference('footer', 'footer1')
    yield 'title-page', package(lines(100), section('<w:titlePg/>', references=refs
                                                    + reference('footer', 'footer2', 'first')),
                                stories=stories)
    stories = {'footer1': ('footer', page)}
    body = (lines(60, 'Roman') + section_break('<w:pgNumType w:fmt="upperRoman" w:start="3"/>', references=refs)
            + lines(60, 'Letter') + section_break('<w:pgNumType w:fmt="lowerLetter" w:start="1"/>'))
    yield 'page-number-formats', package(body + lines(60, 'Decimal'), section(), stories=stories)


def line_numbering_cases():
    def numbered(attributes, body=None, extra=''):
        return package(lines(20) + para(words(100)) + lines(40, start=21) if body is None else body,
                       section(f'<w:lnNumType {attributes}/>' + extra))

    yield 'count-1', numbered('w:countBy="1"')
    yield 'count-5', numbered('w:countBy="5"')
    yield 'start-10', numbered('w:countBy="1" w:start="9"')
    yield 'distance', numbered('w:countBy="1" w:distance="720"')
    yield 'restart-continuous', numbered('w:countBy="1" w:restart="continuous"')
    yield 'restart-page', numbered('w:countBy="1" w:restart="newPage"')
    body = (lines(5) + para(words(40), '<w:suppressLineNumbers/>') + lines(5, start=6)
            + para('', '<w:suppressLineNumbers/>') + lines(5, start=11))
    yield 'suppressed', numbered('w:countBy="1"', body)
    yield 'two-columns', numbered('w:countBy="1"', lines(70), '<w:cols w:num="2" w:space="720"/>')
    numbering = '<w:lnNumType w:countBy="2" w:restart="{}"/>'
    for restart in ('newSection', 'continuous'):
        body = lines(7, 'First') + section_break(numbering.format(restart)) + lines(7, 'Second')
        yield f'sections-{restart.lower()}', package(
            body, section('<w:type w:val="continuous"/>' + numbering.format(restart)))


def pagination_cases():
    long = para(words(95), '{}')
    for widow in (0, 1):
        for fit in (1, 2, 3, 4, 5):
            body = lines(46 - fit) + long.format(f'<w:widowControl w:val="{widow}"/>') + lines(3, 'After')
            yield f'widow-{widow}-fit-{fit}', package(body)
    for fit in (1, 2, 3):
        body = (lines(45 - fit) + para('Heading kept with next', '<w:keepNext/>')
                + long.format('') + lines(3, 'After'))
        yield f'keep-next-fit-{fit}', package(body)
    body = (lines(42) + ''.join(para(f'Chain {index}', '<w:keepNext/>') for index in range(3))
            + long.format('') + lines(3, 'After'))
    yield 'keep-next-chain', package(body)
    body = lines(10) + lines(50, 'Chain', '<w:keepNext/>') + lines(3, 'After')
    yield 'keep-next-longer-than-page', package(body)
    for fit in (2, 4):
        body = lines(46 - fit) + long.format('<w:keepLines/>') + lines(3, 'After')
        yield f'keep-lines-fit-{fit}', package(body)
    body = lines(3) + para('Break before', '<w:pageBreakBefore/><w:spacing w:before="480"/>') + lines(3, 'After')
    yield 'page-break-before-space', package(body)
    for filled in (45, 46):
        body = lines(filled) + para('Spaced paragraph', '<w:spacing w:before="480" w:after="480"/>') + lines(3, 'After')
        yield f'space-before-after-{filled}', package(body)
    body = (lines(3) + para('<w:r><w:br w:type="page"/></w:r>' + run('After manual break'),
                            '<w:spacing w:before="480"/>') + lines(3, 'After'))
    yield 'space-before-manual-break', package(body)
    for rule in ('exact', 'atLeast'):
        for bottom in (1440, 1441, 1460):
            margins = MARGINS.replace('w:bottom="1440"', f'w:bottom="{bottom}"')
            body = lines(60, properties=f'<w:spacing w:line="240" w:lineRule="{rule}"/>')
            yield f'line-{rule.lower()}-bottom-{bottom}', package(body, section(margins=margins))
    for line in (276, 360, 480):
        yield f'line-auto-{line}', package(lines(50, properties=f'<w:spacing w:line="{line}" w:lineRule="auto"/>'))


def column_cases():
    body = lines(30) + para(words(150), '<w:jc w:val="both"/>') + lines(80, start=31)
    yield 'two-separator', package(body, section('<w:cols w:num="2" w:sep="1" w:space="720"/>'))
    yield 'three-equal', package(body, section('<w:cols w:num="3" w:space="360"/>'))
    yield 'two-narrow-gap', package(body, section('<w:cols w:num="2" w:space="0"/>'))
    unequal = ('<w:cols w:num="2" w:equalWidth="0"><w:col w:w="2880" w:space="720"/>'
               '<w:col w:w="5760"/></w:cols>')
    yield 'two-unequal', package(body, section(unequal))
    unequal = ('<w:cols w:num="3" w:sep="1" w:equalWidth="0"><w:col w:w="1440" w:space="360"/>'
               '<w:col w:w="4320" w:space="720"/><w:col w:w="2520"/></w:cols>')
    yield 'three-unequal', package(body, section(unequal))
    body = (lines(5) + para('<w:r><w:br w:type="column"/></w:r>' + run('After column break'))
            + lines(5, start=6) + para('<w:r><w:br w:type="column"/></w:r>' + run('Next page column'))
            + lines(5, start=11))
    yield 'column-breaks', package(body, section('<w:cols w:num="2" w:space="720"/>'))
    body = lines(20) + para(words(60), '<w:keepNext/><w:keepLines/>') + lines(40, start=21)
    yield 'two-keep', package(body, section('<w:cols w:num="2" w:space="720"/>'))


def frame_cases():
    def dropped(letter, frame):
        return (para(run(letter, '<w:position w:val="-10"/><w:sz w:val="117"/>'),
                     f'<w:keepNext/><w:framePr {frame}/><w:spacing w:line="827" w:lineRule="exact"/>'
                     '<w:textAlignment w:val="baseline"/>')
                + para(words(110)) + para(words(40, 5)))

    yield 'drop-cap-three-lines', package(dropped('A', 'w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"'))
    yield 'drop-cap-margin', package(dropped('B', 'w:dropCap="margin" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="page"'))
    yield 'drop-cap-distance', package(dropped('C', 'w:dropCap="drop" w:lines="3" w:hSpace="284" w:wrap="around" w:vAnchor="text" w:hAnchor="text"'))
    for name, frame in (
        ('left', 'w:w="2880" w:hSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:y="1"'),
        ('right', 'w:w="2880" w:hSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:xAlign="right" w:y="1"'),
        ('center', 'w:w="2880" w:hSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:xAlign="center" w:y="1"'),
        ('offset', 'w:w="2880" w:hSpace="180" w:vSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:x="1440" w:y="720"'),
        ('page-anchored', 'w:w="2880" w:hSpace="180" w:wrap="around" w:vAnchor="page" w:hAnchor="page" w:x="2880" w:y="2880"'),
        ('no-wrap', 'w:w="2880" w:wrap="notBeside" w:vAnchor="text" w:hAnchor="margin" w:y="1"'),
        ('fixed-height', 'w:w="2880" w:h="1440" w:hRule="exact" w:hSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin" w:y="1"'),
    ):
        body = (para(words(12)) + para(words(30, 2), f'<w:framePr {frame}/>')
                + para(words(150, 4)) + para(words(60, 6)))
        yield f'text-frame-{name}', package(body)


def hidden_text_cases():
    hidden = '<w:vanish/>'
    yield 'run', package(para(run('Visible start ') + run('hidden words here ', hidden) + run('visible end.'))
                         + para(words(40)))
    merged = (f'<w:p><w:pPr><w:rPr>{hidden}</w:rPr></w:pPr>' + run('First paragraph. ') + '</w:p>'
              + para('Second paragraph joins the first.') + para(words(40)))
    yield 'paragraph-mark', package(merged)
    whole = (para('Before the hidden paragraph.')
             + f'<w:p><w:pPr><w:spacing w:before="480" w:after="480"/><w:rPr>{hidden}</w:rPr></w:pPr>'
             + run('Entirely hidden paragraph.', hidden) + '</w:p>' + para('After the hidden paragraph.'))
    yield 'whole-paragraph', package(whole)
    yield 'tab', package(para(run('Left') + f'<w:r><w:rPr>{hidden}</w:rPr><w:tab/></w:r>'
                              + run('joined') + '<w:r><w:tab/></w:r>' + run('tabbed')))
    yield 'break', package(para(run('Before ') + f'<w:r><w:rPr>{hidden}</w:rPr><w:br/></w:r>'
                                + run('same line ') + f'<w:r><w:rPr>{hidden}</w:rPr><w:br w:type="page"/></w:r>'
                                + run('same page.')))
    yield 'web-hidden', package(para(run('Visible ') + run('web hidden ', '<w:webHidden/>') + run('visible.')))


def default_tab_cases():
    tab = '<w:r><w:tab/></w:r>'
    rows = (para(run('A') + tab + run('B') + tab + run('C') + tab + run('D'))
            + para(run('Longer text here') + tab + run('next') + tab + run('stop'))
            + para(tab * 14 + run('wrapped'))
            + para(run('Hanging') + tab + run(words(30)), '<w:ind w:left="1000" w:hanging="1000"/>')
            + para(run('Hang') + tab + run(words(30)), '<w:ind w:left="1900" w:hanging="1300"/>')
            + para(run('First') + tab + run(words(30)), '<w:ind w:left="500" w:firstLine="700"/>')
            + para(run('Centered') + tab + run('tab'), '<w:jc w:val="center"/>')
            + para(run('Right') + tab + run('tab'), '<w:jc w:val="right"/>')
            + para(run(words(14)) + tab + run(words(20, 3)), '<w:jc w:val="both"/>')
            + para(run('Custom') + tab + run('one') + tab + run('two') + tab + run('three') + tab + run('four'),
                   '<w:tabs><w:tab w:val="left" w:pos="1000"/><w:tab w:val="left" w:pos="2500"/></w:tabs>')
            + para(run('Bar') + tab + run('one') + tab + run('two'),
                   '<w:tabs><w:tab w:val="bar" w:pos="1000"/><w:tab w:val="left" w:pos="2500"/></w:tabs>')
            + para(run('Past margin') + tab + run('one') + tab + run('two'),
                   '<w:tabs><w:tab w:val="left" w:pos="9000"/><w:tab w:val="left" w:pos="10000"/></w:tabs>')
            + para(run('Right past') + tab + run('one') + tab + run('two'),
                   '<w:tabs><w:tab w:val="right" w:pos="9360"/><w:tab w:val="right" w:pos="10000"/></w:tabs>')
            + para(run('Indented') + tab + run('one') + tab + run('two'), '<w:ind w:left="1234"/>')
            + para(run('Negative') + tab + run('one') + tab + run('two'), '<w:ind w:left="-500"/>'))
    for stop in (360, 720, 1134, 2000):
        yield f'stop-{stop}', package(rows, settings=f'<w:defaultTabStop w:val="{stop}"/>')


def list_cases():
    def level(index, fmt, text, *, suffix=None, align='left', left=None, hanging=360, start=1,
              extra='', run_properties=''):
        left = 720 * (index + 1) if left is None else left
        suffix = f'<w:suff w:val="{suffix}"/>' if suffix else ''
        run_properties = f'<w:rPr>{run_properties}</w:rPr>' if run_properties else ''
        return (f'<w:lvl w:ilvl="{index}"><w:start w:val="{start}"/><w:numFmt w:val="{fmt}"/>{extra}{suffix}'
                f'<w:lvlText w:val="{text}"/><w:lvlJc w:val="{align}"/>'
                f'<w:pPr><w:ind w:left="{left}" w:hanging="{hanging}"/></w:pPr>{run_properties}</w:lvl>')

    def numbering(levels):
        return (f'<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>{levels}</w:abstractNum>'
                '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')

    def items(order, text=None):
        return ''.join(
            para(text or f'Item {number} at level {depth} ' + words(18, number),
                 f'<w:numPr><w:ilvl w:val="{depth}"/><w:numId w:val="1"/></w:numPr>')
            for number, depth in enumerate(order))

    order = (0, 1, 2, 2, 1, 0, 1, 1, 2, 0, 0, 1)
    decimal = ''.join(level(i, 'decimal', ''.join(f'%{n}.' for n in range(1, i + 2)), hanging=360 + 180 * i)
                      for i in range(3))
    yield 'decimal-outline', package(items(order), numbering=numbering(decimal))
    mixed = (level(0, 'upperRoman', '%1.', align='right', hanging=180)
             + level(1, 'lowerLetter', '(%2)') + level(2, 'lowerRoman', '%3)', align='right', hanging=180))
    yield 'roman-letter-right', package(items(order), numbering=numbering(mixed))
    for suffix in ('space', 'nothing'):
        levels = ''.join(level(i, 'decimal', ''.join(f'%{n}.' for n in range(1, i + 2)), suffix=suffix)
                         for i in range(3))
        yield f'suffix-{suffix}', package(items(order), numbering=numbering(levels))
    legal = (level(0, 'upperRoman', 'Article %1.') + level(1, 'decimal', '%1.%2', extra='<w:isLgl/>')
             + level(2, 'lowerLetter', '%1.%2.%3', extra='<w:isLgl/>'))
    yield 'legal', package(items(order), numbering=numbering(legal))
    wide = (level(0, 'decimal', 'Section %1:', hanging=360) + level(1, 'decimal', 'Paragraph %1.%2:', hanging=360)
            + level(2, 'decimal', '%1.%2.%3', hanging=360))
    yield 'wide-labels', package(items(order), numbering=numbering(wide))
    bullets = (level(0, 'bullet', '\u2022')
               + level(1, 'bullet', 'o', run_properties='<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Courier New" w:hint="default"/>')
               + level(2, 'bullet', '-'))
    yield 'bullets', package(items(order), numbering=numbering(bullets))
    started = (level(0, 'decimal', '%1.', start=9) + level(1, 'decimalZero', '%2.', start=98)
               + level(2, 'ordinal', '%3', start=1))
    yield 'start-values', package(items((0, 0, 0, 1, 1, 1, 2, 2, 2, 0, 1, 2)), numbering=numbering(started))
    no_restart = (level(0, 'decimal', '%1.') + level(1, 'decimal', '%2.', extra='<w:lvlRestart w:val="0"/>')
                  + level(2, 'decimal', '%3.'))
    yield 'no-restart', package(items(order), numbering=numbering(no_restart))


def character_cases():
    text = words(70)
    for scale in (50, 80, 150, 200):
        yield f'scale-{scale}', package(para(run(text, f'<w:w w:val="{scale}"/>')) + para(text))
    yield 'caps', package(para(run(text.title(), '<w:caps/>')) + para(run(text.title(), '<w:smallCaps/>')))
    body = (para(run('Small ') + run('large ', '<w:sz w:val="72"/>') + run(words(30)))
            + para(run('Raised ', '<w:position w:val="24"/>') + run('lowered ', '<w:position w:val="-24"/>')
                   + run(words(30)))
            + para(run('Arial ', '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="40"/>')
                   + run('Courier ', '<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>') + run(words(30))))
    yield 'mixed-sizes', package(body)
    body = (para(run(text, '<w:spacing w:val="40"/>')) + para(run(text, '<w:spacing w:val="-10"/>'))
            + para(run(text, '<w:spacing w:val="40"/>'), '<w:jc w:val="both"/>'))
    yield 'tracking-wrap', package(body)


COHORTS = {
    'feature-page-setup': ('page-setup-', page_setup_cases),
    'feature-section-breaks': ('section-', section_break_cases),
    'feature-line-numbering': ('line-numbers-', line_numbering_cases),
    'feature-pagination': ('pagination-', pagination_cases),
    'feature-columns': ('columns-', column_cases),
    'feature-frames': ('frame-', frame_cases),
    'feature-hidden-text': ('hidden-', hidden_text_cases),
    'feature-default-tabs': ('default-tab-', default_tab_cases),
    'feature-lists': ('list-', list_cases),
    'feature-characters': ('character-', character_cases),
}


def cases(cohort):
    label, build = COHORTS[cohort]
    for name, parts in build():
        yield f'{PREFIX}{label}{name}', parts


def write(path, parts):
    with ZipFile(path, 'w', compression=ZIP_DEFLATED, compresslevel=9) as archive:
        for name, data in sorted(parts.items()):
            info = ZipInfo(name, (2000, 1, 1, 0, 0, 0))
            info.compress_type = ZIP_DEFLATED
            archive.writestr(info, data.encode('utf-8'))


def generate(directory, cohort):
    for name, parts in cases(cohort):
        write(directory / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, default=ROOT / 'public/fixtures')
    parser.add_argument('cohorts', nargs='*', default=list(COHORTS))
    args = parser.parse_args()
    args.output_directory.mkdir(parents=True, exist_ok=True)
    for cohort in args.cohorts:
        for name in generate(args.output_directory, cohort):
            print(name)
