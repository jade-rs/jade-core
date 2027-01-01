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


def section(properties='', size=LETTER, margins=MARGINS, references='', notes=''):
    # The schema places note properties and the section type before the page size.
    kind = ''
    if properties.startswith('<w:type '):
        end = properties.index('/>') + 2
        kind, properties = properties[:end], properties[end:]
    return f'<w:sectPr>{references}{notes}{kind}{size}{margins}{properties}</w:sectPr>'


def section_break(properties='', **options):
    return f'<w:p><w:pPr>{section(properties, **options)}</w:pPr></w:p>'


def package(body, final_section=None, *, settings='<w:defaultTabStop w:val="720"/>', stories=None,
            numbering=None, styles='', notes=None):
    """Return the parts of one document. `stories` maps a relationship id to
    (kind, paragraphs) for header and footer parts; `notes` maps 'footnotes'
    or 'endnotes' to the note elements that follow the two separators."""
    stories = stories or {}
    overrides = [('document', 'document.main'), ('styles', 'styles'), ('settings', 'settings')]
    relationships = [('rIdStyles', 'styles', 'styles'), ('rIdSettings', 'settings', 'settings')]
    parts = {}
    if numbering is not None:
        overrides.append(('numbering', 'numbering'))
        relationships.append(('rIdNumbering', 'numbering', 'numbering'))
        parts['word/numbering.xml'] = f'<w:numbering xmlns:w="{W}">{numbering}</w:numbering>'
    for kind, content in (notes or {}).items():
        tag = kind[:-1]
        separators = ''.join(
            f'<w:{tag} w:type="{name}" w:id="{index}"><w:p><w:r><w:{name}/></w:r></w:p></w:{tag}>'
            for index, name in enumerate(('separator', 'continuationSeparator')))
        overrides.append((kind, kind))
        relationships.append((f'rId{kind.title()}', kind, kind))
        parts[f'word/{kind}.xml'] = f'<w:{kind} xmlns:w="{W}" xmlns:r="{R}">{separators}{content}</w:{kind}>'
        settings += f'<w:{tag}Pr><w:{tag} w:id="0"/><w:{tag} w:id="1"/></w:{tag}Pr>'
    for key, (kind, content) in stories.items():
        tag = 'hdr' if kind == 'header' else 'ftr'
        overrides.append((key, kind))
        relationships.append((key, kind, key))
        parts[f'word/{key}.xml'] = f'<w:{tag} xmlns:w="{W}" xmlns:r="{R}">{content}</w:{tag}>'
    if '<w:compat>' not in settings:
        settings += ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                     'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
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
        'word/settings.xml': f'<w:settings xmlns:w="{W}">{settings}</w:settings>',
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


def doc_grid_cases():
    def grid(kind, pitch, extra=''):
        return section(f'<w:docGrid w:type="{kind}" w:linePitch="{pitch}"{extra}/>')

    body = lines(10) + para(words(90)) + lines(40, start=11)
    for pitch in (240, 312, 360, 480):
        yield f'lines-{pitch}', package(body, grid('lines', pitch))
    yield 'lines-and-chars-360', package(body, grid('linesAndChars', 360, ' w:charSpace="2048"'))
    yield 'snap-chars-360', package(body, grid('snapToChars', 360, ' w:charSpace="2048"'))
    mixed = (lines(3) + lines(3, 'Free', '<w:snapToGrid w:val="0"/>') + lines(3, start=4)
             + para(run('Large ', '<w:sz w:val="48"/>') + run(words(40)))
             + para(run(words(40)), '<w:spacing w:line="360" w:lineRule="auto"/>')
             + para(run(words(40)), '<w:spacing w:line="280" w:lineRule="exact"/>')
             + para(run(words(40)), '<w:spacing w:line="280" w:lineRule="atLeast"/>')
             + para(run(words(40)), '<w:spacing w:before="100" w:after="100"/>')
             + para(run(words(40), '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/>'))
             + para(run(words(40), '<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/><w:sz w:val="28"/>')))
    for pitch in (312, 360):
        yield f'mixed-{pitch}', package(mixed, grid('lines', pitch))
    yield 'fill-page-360', package(lines(80), grid('lines', 360))
    yield 'fill-page-350', package(lines(80), grid('lines', 350))


def empty_grid_cases():
    # Compare the advance past an empty paragraph with a visible line and
    # a table cell. Sizes are half-points and pitches are twips.
    for size in (20, 24, 28, 32, 36, 42):
        for pitch in (280, 312, 360):
            mark = f'<w:rPr><w:sz w:val="{size}"/></w:rPr>'
            multiple = '<w:spacing w:line="360" w:lineRule="auto"/>'
            cell = ('<w:tbl><w:tblPr><w:tblW w:w="4680" w:type="dxa"/></w:tblPr>'
                    '<w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid><w:tr><w:tc>'
                    '<w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr>'
                    + para('') + '</w:tc></w:tr></w:tbl>')
            grid = section(f'<w:docGrid w:type="lines" w:linePitch="{pitch}"/>')
            for kind, middle in (
                ('blank', para('')),
                ('mark', para('', mark)),
                ('multiple', para('', multiple + mark)),
                ('filled', para('Example')),
                ('cell', cell),
            ):
                parts = package(para('Above') + middle + para('Below'), grid)
                if kind in ('blank', 'filled', 'cell'):
                    parts['word/styles.xml'] = parts['word/styles.xml'].replace(
                        'w:val="24"', f'w:val="{size}"')
                yield f'{kind}-{size}-{pitch}', parts


def story_frame_cases():
    margins = ('<w:pgMar w:top="1440" w:right="900" w:bottom="850" w:left="1470"'
               ' w:header="720" w:footer="992" w:gutter="0"/>')
    for story in ('footer', 'header'):
        for align in ('center', 'right', 'left'):
            frame = ('<w:framePr w:wrap="around" w:vAnchor="text" w:hAnchor="margin"'
                     f' w:xAlign="{align}" w:y="1"/>')
            for kind, content in (('page', field('PAGE')), ('text', run('Story'))):
                key = story + '1'
                body = lines(75, properties='<w:spacing w:line="360" w:lineRule="atLeast"/>')
                section_xml = section(margins=margins, references=reference(story, key))
                parts = package(body, section_xml, stories={
                    key: (story, para(content, frame) + para('')),
                })
                yield f'{story}-{align}-{kind}', parts


def balanced_number_cases():
    for size in (18, 20, 21, 22, 24, 28):
        for family in ('Times New Roman', 'Arial', 'Calibri'):
            props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="ＭＳ 明朝"/>'
                     f'<w:sz w:val="{size}"/>')
            body = ''.join(para(run(text, props), '<w:jc w:val="left"/>') for text in (
                '第1条第2項第3号', '年123月456日789年', '日1月2日3月4日5月6日' * 5,
            ))
            settings = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode"'
                        ' w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
            yield f'{family.lower().replace(" ", "-")}-{size}', package(body, settings=settings)


def substitute_font_cases():
    for size in (20, 21, 24, 28):
        for name, content in (('latin', 'Red fox'), ('cjk', '明日の朝'), ('mixed', '東京 123')):
            props = ('<w:rFonts w:ascii="Liberation Serif" w:hAnsi="Liberation Serif"'
                     ' w:eastAsia="Noto Sans CJK JP"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            mark = f'<w:rPr>{props}</w:rPr>'
            yield f'{name}-{size}', package(para(run(content, props), mark) * 5)


def generated_label_cases():
    num = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
    props = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>'
             '<w:sz w:val="21"/>')
    for kind, label in (('digit', '第%1条'), ('latin', '第A%1条'), ('ascii', '(%1)')):
        numbering = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                     '<w:start w:val="8"/><w:numFmt w:val="decimal"/><w:suff w:val="nothing"/>'
                     f'<w:lvlText w:val="{label}　"/><w:lvlJc w:val="left"/>'
                     f'<w:rPr>{props}</w:rPr></w:lvl></w:abstractNum>'
                     '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
        for enabled in (0, 1):
            settings = (f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{enabled}"/>'
                        '<w:useFELayout/><w:compatSetting w:name="compatibilityMode"'
                        ' w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
            body = para(run('本文の例', props), num + f'<w:rPr>{props}</w:rPr>') * 4
            yield f'{kind}-{enabled}', package(body, settings=settings, numbering=numbering)


def edge_tab_cases():
    for mode in (11, 12, 15):
        settings = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode"'
                    f' w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for kind in ('decimal', 'right', 'center'):
            for delta in (-1, 0, 1, 30, 150):
                stop = f'<w:tab w:val="{kind}" w:pos="{9360 + delta}"/>'
                props = f'<w:tabs>{stop}</w:tabs>'
                tab = '<w:r><w:tab/></w:r>'
                body = ''.join(para(run('Chapter') + tab + tail, props)
                               for tail in (run('1'), run('12'), run('12.5'), field('PAGE')))
                yield f'{mode}-{kind}-{delta + 1}', package(body, settings=settings)


def arial_substitute_cases():
    for face, key in (('Arial Unicode MS', 'missing'), ('Arial', 'arial'), ('ＭＳ 明朝', 'mincho')):
        for size in (18, 21, 24, 28, 37):
            for kind, content in (('latin', 'ABC'), ('mixed', '朝日 A 本'), ('cjk', '朝日本文')):
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                mark = f'<w:rPr>{props}</w:rPr>'
                body = para(run(content, props), mark) * 12
                spaced = '<w:spacing w:line="480" w:lineRule="auto"/>'
                body += para(run(content, props), spaced + mark) + para('End')
                yield f'{key}-{size}-{kind}', package(body)


def character_indent_cases():
    for normal in (18, 21, 24):
        for size in (18, 21, 24):
            for balanced in (0, 1):
                for tracking in (0, 10):
                    settings = (f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balanced}"/>'
                                '<w:useFELayout/><w:compatSetting w:name="compatibilityMode"'
                                ' w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                             f'<w:spacing w:val="{tracking}"/><w:sz w:val="{size}"/>')
                    rows = []
                    for attrs in ('leftChars="300" w:left="1200"',
                                  'leftChars="300" w:firstLineChars="100"',
                                  'leftChars="300" w:hangingChars="100"',
                                  'left="600" w:hangingChars="100"',
                                  'hangingChars="100"', 'firstLineChars="100"'):
                        rows.append(para(run('朝日', props) + '<w:r><w:br/></w:r>' + run('本文', props),
                                         f'<w:ind w:{attrs}/><w:rPr>{props}</w:rPr>'))
                    parts = package(''.join(rows), settings=settings)
                    parts['word/styles.xml'] = parts['word/styles.xml'].replace(
                        '<w:name w:val="Normal"/>',
                        f'<w:name w:val="Normal"/><w:rPr><w:sz w:val="{normal}"/></w:rPr>')
                    yield f'{normal}-{size}-{balanced}-{tracking}', parts


def cjk_face_cases():
    for family, slug in (('SimSun', 'simsun'), ('宋体', 'simsc'), ('ｺﾞｼｯｸ', 'gothic'),
                         ('HG丸ｺﾞｼｯｸM-PRO', 'maru'), ('HGMaruGothicMPRO', 'hgmaru'),
                         ('Meiryo', 'meiryo'), ('Meiryo UI', 'meiryoui'),
                         ('メイリオ', 'meiryoja'), ('ＭＳ ゴシック', 'msgothic'),
                         ('Microsoft YaHei', 'yahei'), ('Arial Unicode MS', 'arialuni'),
                         ('MS-Mincho', 'msmincho'), ('Mincho', 'mincho')):
        for size in (18, 21, 24, 32):
            props = (f'<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="{family}"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            mark = f'<w:rPr>{props}</w:rPr>'
            body = para(run('朝日日本', props), mark) * 12 + para('End')
            yield f'{slug}-{size}', package(body)


def halfwidth_kana_cases():
    for size in (18, 21, 24):
        for space in (-4096, 0, 8192):
            for balanced in (0, 1):
                settings = (f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balanced}"/>'
                            '<w:useFELayout/><w:compatSetting w:name="compatibilityMode"'
                            ' w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="ja-JP"/>')
                mark = f'<w:rPr>{props}</w:rPr>'
                body = ''.join(para(run(text, props), mark) for text in (
                    'ｶﾀｶﾅﾀｲﾄﾙ', 'ﾊﾟﾋﾟﾌﾟﾍﾟﾎﾟ', 'ｶﾞｷﾞｸﾞｹﾞｺﾞ', '半角ｶﾞｲﾄﾞと全角ガイド',
                ))
                grid = f'<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="{space}"/>'
                yield f'{size}-{space + 4096}-{balanced}', package(body, section(grid), settings=settings)


def cell_character_grid_cases():
    for size in (18, 21, 28):
        for space in (-4096, -1363, 0, 4096):
            for adjust in (0, 1):
                settings = (f'<w:compat><w:adjustLineHeightInTable w:val="{adjust}"/>'
                            '<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode"'
                            ' w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="ja-JP"/>')
                mark = f'<w:rPr>{props}</w:rPr>'
                def cell(text, width):
                    return (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                            + para(run(text, props), mark) + '</w:tc>')
                table = ('<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/>'
                         '<w:tblLayout w:type="fixed"/></w:tblPr>'
                         '<w:tblGrid><w:gridCol w:w="2140"/><w:gridCol w:w="7220"/></w:tblGrid>')
                rows = ''.join('<w:tr>' + cell('計測項目', 2140)
                               + cell('文字の間隔と折り返し位置を確認します', 7220)
                               + '</w:tr>' for _ in range(4))
                grid = f'<w:docGrid w:type="linesAndChars" w:linePitch="368" w:charSpace="{space}"/>'
                body = table + rows + '</w:tbl>' + para(run('末尾', props), mark)
                yield f'{size}-{space + 4096}-{adjust}', package(body, section(grid), settings=settings)


def print_origin_cases():
    # Vary paper extents, line pitch and absolute indent independently.
    for width, height in ((12240, 15840), (11906, 16838), (11900, 16840),
                          (15840, 12240), (14000, 14000), (16000, 22500)):
        margins = ('<w:pgMar w:top="0" w:right="0" w:bottom="0" w:left="0"'
                   ' w:header="0" w:footer="0" w:gutter="0"/>')
        size = f'<w:pgSz w:w="{width}" w:h="{height}"/>'
        for kind in ('regular', 'offset'):
            body = []
            for index in range(101):
                indent = (width - 320) * index // 100 if kind == 'regular' else 1200 + index
                pitch = height // 105 if kind == 'regular' else 119 + index % 9
                props = (f'<w:spacing w:line="{pitch}" w:lineRule="exact"/>'
                         f'<w:ind w:left="{indent}"/>')
                body.append(para(run('A', '<w:sz w:val="10"/>'), props))
            yield f'{kind}-{width}', package(''.join(body), section(size=size, margins=margins))
    # Repeat a fixed-width string across half-device-pixel boundaries.
    for family, tag in (('Times New Roman', 'tnr'), ('Arial', 'arial'), ('ＭＳ 明朝', 'ms'),
                        ('ＭＳ ゴシック', 'gothic'), ('游明朝', 'yu'), ('Century', 'cent')):
        text = '一二三四五六七八九十日本語' if tag in ('ms', 'yu', 'gothic') else '1234567890' * 3
        for size in (18, 20, 21, 22, 24, 28, 32):
            props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            mark = f'<w:rPr>{props}</w:rPr>'
            body = ''.join(para(run(text, props), f'<w:ind w:left="{index}"/>' + mark)
                           for index in range(20))
            yield f'{tag}-{size}', package(body)


def print_pitch_cases():
    for base in range(80, 560, 32):
        for size in (10, 23):
            props = ('<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>'
                     f'<w:sz w:val="{size}"/>')
            mark = f'<w:rPr>{props}</w:rPr>'
            body = []
            # Keep each pair exactly 30 points high.
            for i in range(32):
                for j, pitch in enumerate((base + i, 600 - base - i)):
                    fmt = (f'<w:spacing w:line="{pitch}" w:lineRule="exact"/>'
                           f'<w:ind w:left="{(base + i) * 12 + 6 + j * 600}"/>')
                    body.append(para(run('A' if not j else 'B', props), fmt + mark))
            paper = section(size='<w:pgSz w:w="11906" w:h="22500"/>')
            yield f'{size}-{base}', package(''.join(body), paper)


def single_descent_cases():
    families = [('ms', 'ＭＳ 明朝'), ('tnr', 'Times New Roman'), ('arial', 'Arial'),
                ('cent', 'Century'), ('yu', '游明朝'), ('cal', 'Calibri'), ('msg', 'ＭＳ ゴシック'),
                ('meiryo', 'メイリオ'), ('yg', '游ゴシック'), ('cam', 'Cambria'),
                ('tah', 'Tahoma'), ('pms', 'ＭＳ Ｐ明朝')]
    for tag, family in families:
        for base in (12, 44, 76):
            lines = []
            char = '字' if tag in ('ms', 'msg', 'yu', 'yg', 'meiryo', 'pms') else 'a'
            for i in range(32):
                size = i + base
                props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                mark = f'<w:rPr>{props}</w:rPr>'
                spacing = '<w:spacing w:line="240" w:lineRule="auto"/>'
                lines.append(para(run(char, props), spacing + mark))
            yield f'{tag}-{base}', package(''.join(lines))


def grid_pitch_cases(modes, pitches, count):
    settings = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode"'
                ' w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for size in (18, 21, 28):
        props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:val="ja-JP"/>')
        mark = f'<w:rPr>{props}</w:rPr>'
        body = ''.join(para(run('文書の一行です', props), mark) for _ in range(count))
        for mode in modes:
            for value, tag in pitches:
                attrs = f' w:linePitch="{value}"' if value is not None else ''
                grid = f'<w:docGrid w:type="{mode}" w:charSpace="0"{attrs}/>'
                yield f'{size}-{mode.lower()}-{tag}', package(body, section(grid), settings=settings)


def implicit_grid_pitch_cases():
    return grid_pitch_cases(('linesAndChars', 'snapToChars'),
                            ((None, 'missing'), (0, 'zero'), (368, 'pitch')), 8)


def short_grid_pitch_cases():
    pitches = ((1, '1'), (2, '2'), (7, '7'), (100, '100'), (151, '151'), (160, '160'))
    return grid_pitch_cases(('linesAndChars', 'lines'), pitches, 27)


def baseline_rounding_cases():
    for tag, family in [('ms', 'ＭＳ 明朝'), ('tnr', 'Times New Roman'), ('arial', 'Arial'),
                        ('cent', 'Century'), ('yu', '游明朝'), ('cal', 'Calibri')]:
        for kind in ('single', 'exact', 'auto', 'grid', 'multiline', 'sparse'):
            lines = []
            chars = '字' if tag in ('ms', 'yu') else 'a'
            for i in range(24):
                size = i + 14 if kind != 'sparse' else 21
                props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                mark = f'<w:rPr>{props}</w:rPr>'
                pitch = 300 + i if kind == 'exact' else 240
                if kind == 'auto':
                    pitch = 300
                rule = 'exact' if kind == 'exact' else 'auto'
                spacing = f'<w:spacing w:line="{pitch}" w:lineRule="{rule}"/>'
                if kind == 'sparse':
                    spacing = f'<w:spacing w:before="{i}"/>'
                text = run(chars, props)
                if kind == 'multiline':
                    text += '<w:r><w:br/></w:r>' + text
                lines.append(para(text, spacing + mark))
            grid = '<w:docGrid w:type="lines" w:linePitch="360"/>' if kind == 'grid' else ''
            yield f'{tag}-{kind}', package(''.join(lines), section(grid))


def automatic_pitch_cases():
    for tag, family in [('ms', 'ＭＳ 明朝'), ('tnr', 'Times New Roman'), ('arial', 'Arial'),
                        ('cent', 'Century'), ('yu', '游明朝'), ('cal', 'Calibri')]:
        for multiplier in (180, 220, 241, 276, 360, 600):
            body = []
            for size in range(14, 39):
                props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                mark = f'<w:rPr>{props}</w:rPr>'
                pitch = f'<w:spacing w:line="{multiplier}" w:lineRule="auto"/>'
                body.append(para(run('字' if tag in ('ms', 'yu') else 'a', props), pitch + mark))
            yield f'{tag}-{multiplier}', package(''.join(body))


def _drawing_above_table(offsets, counts, preceding):
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for wrap, tag in [('band', '<wp:wrapTopAndBottom/>'),
                      ('square', '<wp:wrapSquare wrapText="bothSides"/>'),
                      ('none', '<wp:wrapNone/>')]:
        for y in offsets:
            for count in counts:
                anchor = (
                    f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
                    '<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" '
                    'relativeHeight="10" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">'
                    '<wp:simplePos x="0" y="0"/>'
                    '<wp:positionH relativeFrom="page"><wp:posOffset>2844800</wp:posOffset></wp:positionH>'
                    f'<wp:positionV relativeFrom="page"><wp:posOffset>{y * 12700}</wp:posOffset></wp:positionV>'
                    '<wp:extent cx="1219200" cy="609600"/>'
                    f'{tag}<wp:docPr id="1" name="Mark"/><wp:cNvGraphicFramePr/>'
                    f'{shape_graphic("shape")}</wp:anchor></w:drawing></w:r>')
                rows = ''.join(
                    '<w:tr><w:trPr><w:trHeight w:val="420" w:hRule="exact"/></w:trPr>'
                    '<w:tc><w:tcPr><w:tcW w:w="8280" w:type="dxa"/></w:tcPr>'
                    + para(f'Cell {i}', line) + '</w:tc></w:tr>' for i in range(count))
                table = ('<w:tbl><w:tblPr><w:tblW w:w="8280" w:type="dxa"/></w:tblPr>'
                         '<w:tblGrid><w:gridCol w:w="8280"/></w:tblGrid>' + rows + '</w:tbl>')
                middle = lines(preceding, properties=line) if preceding else para('Text', line)
                body = para(anchor + run('Anchor'), line) + middle + table + para('After', line)
                yield f'{wrap}-{y}-{count}', package(body)


def table_clearance_cases():
    yield from _drawing_above_table((80, 96, 120, 156, 192, 280), (3, 8), 0)


def table_foot_cases():
    yield from _drawing_above_table((606, 630, 651, 661, 683, 719), (5, 32), 28)


def sheet_page_cases():
    for mode, settings in [('two', '<w:printTwoOnOne/>'), ('off', '<w:printTwoOnOne w:val="0"/>'),
                           ('book', '<w:bookFoldPrinting/>')]:
        for name, w, h in [('letter', 12240, 15840), ('wide', 15840, 12240), ('tall', 11907, 16840)]:
            for orient in ('portrait', 'landscape'):
                size = f'<w:pgSz w:w="{w}" w:h="{h}" w:orient="{orient}"/>'
                line = '<w:spacing w:line="400" w:lineRule="exact"/>'
                body = para('Opening', line + '<w:jc w:val="center"/>') + lines(34, properties=line)
                yield f'{mode}-{name}-{orient}', package(body, section(size=size), settings=settings)


def script_substitute_cases():
    for kind in ('swiss', 'roman', 'modern', 'auto'):
        for script in ('80', '00', '01'):
            for panose in ('', '020B0300000000000000', '02020300000000000000'):
                face = f'Missing {kind} {script} {panose[:4] or "0"}'
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                         '<w:sz w:val="22"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                ppr = f'<w:rPr>{props}</w:rPr>'
                body = ''.join(para(run(t, props), ppr) for t in ('日本語の表示と行送り', '文字列', 'abc', '123', '日本語'))
                parts = package(body, section('<w:docGrid w:type="lines" w:linePitch="360"/>'))
                override = f'<Override PartName="/word/fontTable.xml" ContentType="{CONTENT}fontTable+xml"/>'
                rel = f'<Relationship Id="rIdTable" Type="{REL}fontTable" Target="fontTable.xml"/>'
                parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>', override + '</Types>')
                key = 'word/_rels/document.xml.rels'
                parts[key] = parts[key].replace('</Relationships>', rel + '</Relationships>')
                design = f'<w:panose1 w:val="{panose}"/>' if panose else ''
                parts['word/fontTable.xml'] = (
                    f'<w:fonts xmlns:w="{W}"><w:font w:name="{face}">{design}'
                    f'<w:charset w:val="{script}"/><w:family w:val="{kind}"/>'
                    '<w:pitch w:val="variable"/></w:font></w:fonts>')
                yield f'{kind}-{script}-{panose[:4].lower() or "none"}', parts


def grid_blank_line_cases():
    for tag, face, size in [('yu', 'Yu Gothic', 22), ('ms', 'ＭＳ 明朝', 21),
                            ('large', 'ＭＳ 明朝', 30), ('arial', 'Arial', 34)]:
        for k in (240, 276):
            for kind in ('empty', 'manual', 'same', 'space'):
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                mark = f'<w:rPr>{props}</w:rPr>'
                ppr = f'<w:spacing w:line="{k}" w:lineRule="auto"/>{mark}'
                text = '文字' if tag != 'arial' else 'abc'
                word = run(text, props)
                blank = f'<w:r>{mark}<w:br/></w:r>'
                if kind == 'empty':
                    body = para(word, ppr) + f'<w:p><w:pPr>{ppr}</w:pPr></w:p>' + para(word, ppr)
                elif kind == 'same':
                    body = para(f'<w:r>{mark}<w:t>{text}</w:t><w:br/><w:br/><w:t>{text}</w:t></w:r>', ppr)
                else:
                    space = run(' ', props) if kind == 'space' else ''
                    body = para(word + blank + space + blank + word, ppr)
                body += para(word, ppr)
                yield f'{tag}-{k}-{kind}', package(body, section('<w:docGrid w:type="lines" w:linePitch="360"/>'))


def grid_minimum_cases():
    for tag, face, size in [('yu', 'Yu Gothic', 22), ('ms', 'ＭＳ 明朝', 21), ('arial', 'Arial', 20)]:
        for minimum in (0, 1, 100, 300, 360, 420, 740):
            for align in ('default', 'baseline'):
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                ppr = f'<w:spacing w:line="{minimum}" w:lineRule="atLeast"/>'
                if align == 'baseline':
                    ppr += '<w:textAlignment w:val="baseline"/>'
                ppr += f'<w:rPr>{props}</w:rPr>'
                word = run('文字' if tag != 'arial' else 'abc', props)
                body = para(word + '<w:r><w:br/></w:r>' + word, ppr) + para(word, ppr) * 4
                yield f'{tag}-{minimum}-{align}', package(body, section('<w:docGrid w:type="lines" w:linePitch="360"/>'))


def character_hanging_tab_cases():
    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
             '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    settings = ('<w:defaultTabStop w:val="840"/><w:characterSpacingControl w:val="compressPunctuation"/>'
                '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for form, indent in [('chars', 'w:hangingChars="300"'),
                         ('both', 'w:left="630" w:hangingChars="300" w:hanging="630"'),
                         ('points', 'w:left="630" w:hanging="630"'), ('left', 'w:left="630"')]:
        for stop in (0, 630, 720, 929, 1701):
            for align in ('both', 'left'):
                tabs = f'<w:tabs><w:tab w:val="left" w:pos="{stop}"/></w:tabs>' if stop else ''
                ppr = (tabs + f'<w:adjustRightInd w:val="0"/><w:ind {indent}/><w:jc w:val="{align}"/>'
                       f'<w:textAlignment w:val="baseline"/><w:rPr>{props}</w:rPr>')
                rows = []
                for label in ('題名', '第１条', '第２条　', '第三項の例'):
                    tab = '<w:r><w:tab/></w:r>'
                    body = run(label, props) + tab + run('文字とタブの配置を確認する' * 5, props)
                    rows.append(para(body, ppr))
                rows.append(para(run('見出し', props), ppr))
                yield f'{form}-{stop}-{align}', package(
                    ''.join(rows), section('<w:docGrid w:type="lines" w:linePitch="360"/>'), settings=settings)


def tab_line_height_cases():
    for tag, family in [('ms', 'ＭＳ 明朝'), ('arial', 'Arial')]:
        def props(size):
            return (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                    f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for kind in ('grid', 'none', 'minimum'):
            for order in ('start', 'end', 'inside', 'alone'):
                spacing = ('<w:spacing w:line="360" w:lineRule="atLeast"/>' if kind == 'minimum'
                           else '<w:spacing w:line="276" w:lineRule="auto"/>')
                rows = []
                for tsize, size in ((14, 21), (21, 36), (36, 21), (48, 28), (24, 16), (22, 22)):
                    tab = f'<w:r><w:rPr>{props(tsize)}</w:rPr><w:tab/></w:r>'
                    word = run('文' if tag == 'ms' else 'a', props(size))
                    ppr = spacing + f'<w:rPr>{props(21)}</w:rPr>'
                    text = {'start': tab + word, 'end': word + tab,
                            'inside': word + tab + word, 'alone': tab}[order]
                    rows.append(para(text, ppr))
                    rows.append(para(run('X', props(21)), ppr))
                extent = '<w:docGrid w:type="lines" w:linePitch="316"/>' if kind == 'grid' else ''
                yield f'{tag}-{kind}-{order}', package(''.join(rows), section(extent))


def group_overlap_cases():
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    group_ns = 'http://schemas.microsoft.com/office/word/2010/wordprocessingGroup'
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    single = shape_graphic('shape')
    left = single[single.index('<wps:wsp>'):single.index('</a:graphicData>')]
    right = left.replace('x="0" y="0"', 'x="1219200" y="0"').replace('62BFA2', 'BCA760')
    pair = ('<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
            f'<a:graphicData uri="{group_ns}"><wpg:wgp><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm>'
            '<a:off x="0" y="0"/><a:ext cx="4064000" cy="609600"/>'
            '<a:chOff x="0" y="0"/><a:chExt cx="2438400" cy="609600"/>'
            f'</a:xfrm></wpg:grpSpPr>{left}{right}</wpg:wgp></a:graphicData></a:graphic>')
    single = single.replace('1219200', '4064000')

    def anchor(index, y, overlap, graphic):
        return (
            f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}" xmlns:wpg="{group_ns}">'
            '<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" '
            f'relativeHeight="{index}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="{overlap}">'
            '<wp:simplePos x="0" y="0"/>'
            '<wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH>'
            f'<wp:positionV relativeFrom="paragraph"><wp:posOffset>{y * 12700}</wp:posOffset></wp:positionV>'
            '<wp:extent cx="4064000" cy="609600"/>'
            '<wp:wrapSquare wrapText="bothSides"/>'
            f'<wp:docPr id="{index}" name="Mark {index}"/><wp:cNvGraphicFramePr/>'
            f'{graphic}</wp:anchor></w:drawing></w:r>')

    for order, a, b in [('first', pair, single), ('last', single, pair), ('both', pair, pair)]:
        for base in (-96, 0, 36):
            for overlap in (0, 1):
                for offset in (13, 86):
                    draw = anchor(1, base, 1, a) + anchor(2, base + offset, overlap, b)
                    body = para(draw + run(words(86)), line) + lines(6, properties=line)
                    yield f'{order}-{base+96}-{overlap}-{offset}', package(body)


def legacy_bold_cases():
    for tag, family in [('ms', 'ＭＳ 明朝'), ('gothic', 'ＭＳ ゴシック')]:
        for weight, markup in [('bold', '<w:b/>'), ('plain', '')]:
            for align in ('left', 'center'):
                for kind in ('11', '12', '14', '15'):
                    rows = []
                    for size in (16, 18, 20, 21, 22, 23, 24, 26, 27, 28, 30, 32, 34, 36, 40):
                        props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                                 f'{markup}<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                        ppr = (f'<w:spacing w:line="480" w:lineRule="exact"/><w:jc w:val="{align}"/>'
                               f'<w:rPr>{props}</w:rPr>')
                        rows.append(para(run('文字位置を確認する検証文書です', props), ppr))
                    settings = ('<w:compat><w:useWord97LineBreakRules/>'
                                f'<w:compatSetting w:name="compatibilityMode" '
                                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{kind}"/></w:compat>')
                    yield f'{tag}-{weight}-{align}-{kind}', package(''.join(rows), settings=settings)


def floating_text_anchor_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for count in (12, 20, 24, 28, 32, 34):
        for offset in (0, 48, 128, 256):
            for kind in ('split', 'fixed'):
                rule = '' if kind == 'split' else '<w:cantSplit/>'
                rows = []
                for num, height in enumerate((120, 36, 36)):
                    cell = ('<w:tcPr><w:tcW w:w="2520" w:type="dxa"/></w:tcPr>'
                            + para(f'Cell {num + 1}', line))
                    rows.append(f'<w:tr><w:trPr>{rule}<w:trHeight w:val="{height * 20}"/></w:trPr>'
                                f'<w:tc>{cell}</w:tc></w:tr>')
                table = ('<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" '
                         f'w:tblpX="5100" w:tblpY="{offset * 20}"/><w:tblOverlap w:val="never"/>'
                         '<w:tblW w:w="2520" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                         '</w:tblPr><w:tblGrid><w:gridCol w:w="2520"/></w:tblGrid>'
                         + ''.join(rows) + '</w:tbl>')
                body = lines(count, properties=line) + table + lines(5, 'After', line)
                settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                yield f'{kind}-{count}-{offset}', package(body, settings=settings)


def minimum_row_pagination_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'

    def wrap(cell, width, height):
        rule = f'<w:trHeight w:val="{height * 20}"/>' if height else ''
        return ('<w:tbl><w:tblPr>'
                f'<w:tblW w:w="{width}" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                f'<w:tblGrid><w:gridCol w:w="{width}"/></w:tblGrid><w:tr><w:trPr>{rule}</w:trPr>'
                f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                f'{cell}</w:tc></w:tr></w:tbl>')

    for kind in ('nested', 'lines'):
        for mode in (12, 15):
            for count in (12, 40):
                for minimum in (0, 96, 180, 480, 640, 720):
                    inner = lines(count, 'Cell', line)
                    if kind == 'nested':
                        inner = wrap(inner, 3600, 0) + para('End cell', line)
                    body = lines(26, properties=line) + wrap(inner, 6400, minimum) + lines(3, 'After', line)
                    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                    yield f'{kind}-{mode}-{count}-{minimum}', package(body, settings=settings)


def print_alignment_cases():
    for tag, family, ch in [('ms', 'ＭＳ 明朝', '漢'), ('arial', 'Arial', 'a')]:
        for width, left, right in [(11907, 1134, 1134), (11906, 1418, 1418),
                                   (11906, 851, 1134), (11906, 1474, 851),
                                   (12240, 1234, 1345), (12240, 1440, 1440)]:
            end = section(size=f'<w:pgSz w:w="{width}" w:h="16838"/>',
                          margins=f'<w:pgMar w:top="851" w:right="{right}" w:bottom="851" w:left="{left}" '
                                  'w:header="425" w:footer="425" w:gutter="0"/>')
            for align in ('left', 'center', 'right'):
                props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                         '<w:sz w:val="32"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                ppr = (f'<w:spacing w:line="460" w:lineRule="exact"/><w:jc w:val="{align}"/>'
                       f'<w:rPr>{props}</w:rPr>')
                rows = [para(run(ch * count, props), ppr) for count in range(1, 24)]
                yield f'{tag}-{align}-{width}-{left}-{right}', package(''.join(rows), end)


def floating_text_split_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for count in (22, 28, 32):
        for offset in (48, 128, 196):
            for kind in ('split12', 'fixed12', 'split15', 'fixed15'):
                rule = '' if kind.startswith('split') else '<w:cantSplit/>'
                rows = []
                for num, height in enumerate((120, 36, 36)):
                    cell = ('<w:tcPr><w:tcW w:w="2520" w:type="dxa"/></w:tcPr>'
                            + (lines(7, 'Cell', line) if num == 0 else para(f'End {num}', line)))
                    rows.append(f'<w:tr><w:trPr>{rule}<w:trHeight w:val="{height * 20}"/></w:trPr>'
                                f'<w:tc>{cell}</w:tc></w:tr>')
                table = ('<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" '
                         f'w:tblpX="5100" w:tblpY="{offset * 20}"/><w:tblOverlap w:val="never"/>'
                         '<w:tblW w:w="2520" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                         '</w:tblPr><w:tblGrid><w:gridCol w:w="2520"/></w:tblGrid>'
                         + ''.join(rows) + '</w:tbl>')
                body = lines(count, properties=line) + table + lines(5, 'After', line)
                settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                            'w:uri="http://schemas.microsoft.com/office/word" w:val="%s"/></w:compat>')
                yield f'{kind}-{count}-{offset}', package(body, settings=settings % kind[-2:])


def floating_text_automatic_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for count in (22, 28, 32):
        for offset in (48, 128, 196):
            for kind in ('split14', 'fixed14', 'split15', 'fixed15'):
                rule = '' if kind.startswith('split') else '<w:cantSplit/>'
                rows = []
                for num, height in enumerate((120, 36, 36)):
                    cell = ('<w:tcPr><w:tcW w:w="2520" w:type="dxa"/></w:tcPr>'
                            + (lines(7, 'Cell', line) if num == 0 else para(f'End {num}', line)))
                    rows.append(f'<w:tr><w:trPr>{rule}</w:trPr>'
                                f'<w:tc>{cell}</w:tc></w:tr>')
                table = ('<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" '
                         f'w:tblpX="5100" w:tblpY="{offset * 20}"/><w:tblOverlap w:val="never"/>'
                         '<w:tblW w:w="2520" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                         '</w:tblPr><w:tblGrid><w:gridCol w:w="2520"/></w:tblGrid>'
                         + ''.join(rows) + '</w:tbl>')
                body = lines(count, properties=line) + table + lines(5, 'After', line)
                settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                            'w:uri="http://schemas.microsoft.com/office/word" w:val="%s"/></w:compat>')
                yield f'{kind}-{count}-{offset}', package(body, settings=settings % kind[-2:])


def _drawing_after_table(width, x):
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    width_emu = width * 12700

    def anchor(index, y, overlap, graphic, height):
        return (
            f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
            '<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" '
            f'relativeHeight="{index}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="{overlap}">'
            '<wp:simplePos x="0" y="0"/>'
            '<wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH>'
            f'<wp:positionV relativeFrom="paragraph"><wp:posOffset>{y * 12700}</wp:posOffset></wp:positionV>'
            f'<wp:extent cx="{width_emu}" cy="{height * 12700}"/>'
            '<wp:wrapSquare wrapText="bothSides"/>'
            f'<wp:docPr id="{index}" name="Mark {index}"/><wp:cNvGraphicFramePr/>'
            f'{graphic}</wp:anchor></w:drawing></w:r>')


    for offset in (0, 96, 250):
        for height in (90, 200, 510):
            for policy in ('never', 'overlap'):
                for allow in (0, 1):
                    cell = ('<w:tcPr><w:tcW w:w="2520" w:type="dxa"/></w:tcPr>' + para('Cell', line))
                    table = ('<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" '
                             f'w:tblpX="{x}" w:tblpY="{offset * 20}"/><w:tblOverlap w:val="{policy}"/>'
                             '<w:tblW w:w="2520" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                             '<w:tblGrid><w:gridCol w:w="2520"/></w:tblGrid><w:tr><w:trPr>'
                             f'<w:trHeight w:val="3800"/></w:trPr><w:tc>{cell}</w:tc></w:tr></w:tbl>')
                    shape = shape_graphic('shape').replace('1219200', str(width_emu))
                    shape = shape.replace('609600', str(height * 12700))
                    draw = anchor(1, 20, allow, shape, height)
                    body = table + para(draw + run(words(56)), line) + lines(4, properties=line)
                    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                    yield f'{policy}-{allow}-{offset}-{height}', package(body, settings=settings)

def drawing_after_table_cases():
    yield from _drawing_after_table(320, 5100)


def drawing_right_of_table_cases():
    yield from _drawing_after_table(190, 1200)


def large_drawing_after_table_cases():
    yield from _drawing_after_table(404, 5100)


def _character_pitch_rows(family, pitch, align):
    rows = []
    for size in (16, 18, 20, 21, 22, 23, 24, 26, 27, 28, 30, 32, 34, 36, 40):
        props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        ppr = (f'<w:spacing w:line="480" w:lineRule="exact"/><w:jc w:val="{align}"/>'
               f'<w:rPr>{props}</w:rPr>')
        rows.append(para(run('文字位置を確認する検証文書です天地玄黄', props), ppr))
    end = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="335" w:charSpace="{pitch}"/>')
    return package(''.join(rows), end)


def print_character_pitch_cases():
    for tag, family in [('ms', 'ＭＳ 明朝'), ('yu', '游明朝'), ('hg', 'HG丸ｺﾞｼｯｸM-PRO')]:
        for pitch in (-4251, -2048, -792, 0, 512, 2048, 4096):
            for align in ('left', 'center'):
                yield f'{tag}-{pitch + 5000}-{align}', _character_pitch_rows(family, pitch, align)


def character_pitch_rounding_cases():
    # Values on either side of whole and half dots at a 600 dpi pitch.
    for pitch in (-4535, -4301, -4280, -4070, -3891, -2530, -2285, -2000, -1950, -1160, -900,
                  -842, -818, -810, -795, -760, -722, -695, -545, -414, -320, -260, -222,
                  -184, -126, -78, 80, 202, 256, 346, 420, 552, 727, 888, 1234, 1700,
                  2190, 2311, 3378, 4422):
        yield f'ms-{pitch + 5000}-left', _character_pitch_rows('ＭＳ 明朝', pitch, 'left')


def explicit_minimum_row_cases():
    before = '<w:spacing w:line="400" w:lineRule="exact"/>'
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for count in (27, 28, 29):
        for kind, value in [('explicit', ' w:hRule="atLeast"'), ('implicit', '')]:
            for minimum in (12, 36, 60, 75, 88, 90, 120):
                content = ''.join(para(c) for c in 'ABCDEFGH')
                table = ('<w:tbl><w:tblPr><w:tblW w:w="2000" w:type="dxa"/>'
                         '<w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>'
                         f'<w:tr><w:trPr><w:trHeight w:val="{minimum * 20}"{value}/></w:trPr>'
                         f'<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{content}</w:tc></w:tr></w:tbl>')
                yield f'{kind}-{count}-{minimum}', package(para('x', before) * count + table + para('Z'), settings=settings)


def _page_break_marks(after_table, mode=15, boundary=False):
    """Vary which paragraph owns the break and how much room is left above it."""
    br = '<w:br w:type="page"/>'
    marker = f'<w:r>{br}</w:r>'
    end = section('<w:docGrid w:type="lines" w:linePitch="360"/>')
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
    gaps = (0, 9, 17, 18, 19, 27, 35, 36, 37, 43, 48, 53, 54, 55, 72)
    if boundary:
        # Twips around the fit boundary of an 18pt line on a line grid.
        gaps = (275, 284, 288, 290, 294, 296, 298, 300, 303, 308, 312, 316, 320, 324,
                328, 330, 332, 334, 336, 338, 340, 348, 352, 356, 358, 359, 360, 361)
    for gap in gaps:
        room = gap if boundary else gap * 20
        if after_table:
            previous = ('<w:tbl><w:tblPr><w:tblW w:w="3600" w:type="dxa"/></w:tblPr>'
                        '<w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid><w:tr><w:trPr>'
                        f'<w:trHeight w:val="{12960 - room}"/></w:trPr>'
                        '<w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/></w:tcPr>'
                        + para('Cell') + '</w:tc></w:tr></w:tbl>')
        else:
            previous = lines(30, properties='<w:spacing w:line="360" w:lineRule="exact"/>')
            previous += para('Last line', f'<w:spacing w:line="360" w:lineRule="exact" w:after="{1800 - room}"/>')
        for key, middle in [
            ('only', para(marker) + para('Target')),
            ('empty', '<w:p/>' + para(marker) + para('Target')),
            ('lead', '<w:p/>' + para(f'<w:r>{br}<w:t>Target</w:t></w:r>')),
            ('runs', '<w:p/>' + para(marker + run('Target'))),
            ('last', para(f'<w:r><w:t>Before</w:t>{br}</w:r>') + para('Target')),
            ('separate', para(run('Before') + marker) + para('Target')),
        ]:
            if not boundary or key in ('only', 'lead', 'last'):
                yield f'{key}-{gap}', package(previous + middle + para('End'), end, settings=settings)


def legacy_page_break_mark_cases():
    yield from _page_break_marks(False, mode=11)


def compressed_face_cases():
    samples = ('文字位置を確認する検証文書天地玄黄', '（目的）「確認」の、内容。', '事例１２３第１２条と第３条の取扱い')
    for tag, family in [('hg', 'HG丸ｺﾞｼｯｸM-PRO'), ('yu', '游ゴシック'), ('meiryo', 'メイリオ'), ('ms', 'ＭＳ 明朝')]:
        for mode in (11, 15):
            for align in ('left', 'center', 'right'):
                rows = []
                for size in (18, 20, 21, 22, 24, 28, 32):
                    props = (f'<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="{family}"/>'
                             f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                    ppr = (f'<w:spacing w:line="480" w:lineRule="exact"/><w:jc w:val="{align}"/>'
                           f'<w:rPr>{props}</w:rPr>')
                    rows.extend(para(run(t, props), ppr) for t in samples)
                settings = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                            '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useWord97LineBreakRules/>'
                            '<w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                            f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                yield f'{tag}-{mode}-{align}', package(''.join(rows), settings=settings)


def paragraph_fit_break_cases():
    yield from _page_break_marks(True, boundary=True)


def table_page_break_mark_cases():
    yield from _page_break_marks(True)


def paragraph_page_break_mark_cases():
    yield from _page_break_marks(False)


def consecutive_page_break_cases():
    br = '<w:br w:type="page"/>'
    marker = f'<w:r>{br}</w:r>'
    end = section('<w:docGrid w:type="lines" w:linePitch="360"/>')
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for gap in (0, 9, 16, 17, 18, 27, 35, 36, 53, 54, 72):
        previous = lines(30, properties='<w:spacing w:line="360" w:lineRule="exact"/>')
        previous += para('Last line', f'<w:spacing w:line="360" w:lineRule="exact" w:after="{(90 - gap) * 20}"/>')
        for key, middle in [
            ('inside', para(f'<w:r><w:t>Before</w:t>{br}<w:t>Target</w:t></w:r>')),
            ('inserted', para(run('Before') + marker + run('Target'))),
            ('own', para('Before') + para(marker) + para('Target')),
            ('before', para('Before') + para(marker + run('Target'))),
            ('single', para(f'<w:r>{br}{br}<w:t>Target</w:t></w:r>')),
            ('adjacent', para(marker + marker + run('Target'))),
            ('two', para(marker) + para(marker) + para('Target')),
            ('double', para(f'<w:r>{br}{br}</w:r>') + para('Target')),
        ]:
            yield f'{key}-{gap}', package(previous + middle + para('End'), end, settings=settings)


def print_indent_cases():
    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
             '<w:sz w:val="22"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    for left in (1134, 1418, 1474, 1701, 1440, 567, 870, 1545):
        end = section(size='<w:pgSz w:w="11906" w:h="16838"/>',
                      margins=f'<w:pgMar w:top="1418" w:right="1418" w:bottom="1418" w:left="{left}" '
                              'w:header="851" w:footer="992" w:gutter="0"/>')
        for kind in ('one', 'two', 'hang', 'first', 'center', 'right'):
            rows = []
            for indent in (0, 1, 20, 28, 76, 81, 118, 120, 135, 150, 170, 200, 210, 211, 220, 230, 240, 260, 286, 315, 347, 394, 400, 425, 470, 650, 842, 910):
                alignment = kind if kind in ('center', 'right') else 'left'
                spec = {
                    'two': f'w:left="{indent}" w:firstLine="211"',
                    'first': f'w:firstLine="{indent}"',
                    'hang': f'w:left="480" w:hanging="{indent}"',
                }.get(kind, f'w:left="{indent}"')
                ppr = (f'<w:spacing w:line="400" w:lineRule="exact"/><w:ind {spec}/>'
                       f'<w:jc w:val="{alignment}"/><w:rPr>{props}</w:rPr>')
                rows.append(para(run('印刷位置', props), ppr))
            yield f'{kind}-{left}', package(''.join(rows), end)


def fragment_print_cases():
    for size in (21, 22, 24):
        for pitch in (-4251, 0):
            for kind in ('plain', 'split', 'color', 'underline', 'size', 'latin', 'space', 'change'):
                rows = []
                props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                middle = {
                    'color': props + '<w:color w:val="314ADE"/>',
                    'underline': props + '<w:u w:val="single"/>',
                    'size': props.replace(f'"{size}"', '"26"'),
                    'change': props.replace('ＭＳ 明朝', 'ＭＳ ゴシック'),
                }.get(kind, props)
                ppr = ('<w:autoSpaceDE w:val="0"/><w:autoSpaceDN w:val="0"/>'
                       '<w:spacing w:line="360" w:lineRule="exact"/>' + f'<w:rPr>{props}</w:rPr>')
                for count in (1, 2, 5):
                    for length in range(1, 8):
                        a, b, c = '春'*length, {'latin': '3', 'space': ' '}.get(kind, '夏')*count, '秋冬東西南北'
                        content = run(a + b + c, props) if kind == 'plain' else (
                            run(a, props) + run(b, middle) + run(c, props))
                        rows.append(para(content, ppr))
                end = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="320" w:charSpace="{pitch}"/>')
                yield f'{kind}-{size}-{pitch+5000}', package(''.join(rows), end)


def print_space_cases():
    for tag, latin, family in [('ms', 'ＭＳ 明朝', 'ＭＳ 明朝'), ('times', 'Times New Roman', 'ＭＳ 明朝'),
                                ('yu', '游明朝', '游明朝'), ('gothic', 'Arial', 'ＭＳ ゴシック')]:
        for size in (18, 21, 22, 24):
            props = (f'<w:rFonts w:ascii="{latin}" w:hAnsi="{latin}" w:eastAsia="{family}"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            ppr = ('<w:autoSpaceDE w:val="0"/><w:autoSpaceDN w:val="0"/>'
                   '<w:spacing w:line="360" w:lineRule="exact"/>' + f'<w:rPr>{props}</w:rPr>')
            for label, space in [('wide', '　'), ('thin', ' '), ('both', ' 　')]:
                rows = []
                for count in (1, 2, 4):
                    for length in range(7):
                        rows.append(para(run('春'*length + space*count + '夏秋冬東西南北', props), ppr))
                yield f'{tag}-{size}-{label}', package(''.join(rows))


def print_kana_kerning_cases():
    for name, family in [('yu', '游明朝'), ('yg', '游ゴシック'), ('ms', 'ＭＳ 明朝')]:
        for size in (18, 21, 22, 24, 26, 32):
            for enabled in (False, True):
                props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}" w:hint="eastAsia"/>'
                         f'<w:kern w:val="{2 if enabled else 0}"/><w:sz w:val="{size}"/>'
                         '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                ppr = ('<w:spacing w:line="480" w:lineRule="exact"/>' + f'<w:rPr>{props}</w:rPr>')
                rows = []
                for text in ('グマグマグマグマ', 'プログラミングマニュアル', 'キャラクターデザイン', 'アイウエオカキクケコ',
                             'メッセージカード', 'クリスマスツリー', 'フォントサイズ', 'チームワーク',
                             'かなとカナの文字間隔', '印刷テスト', '「あいうえお」の行', 'アーキテクチャ'):
                    rows.append(para(run(text, props), ppr))
                yield f'{name}-{size}-{int(enabled)}', package(''.join(rows))


def print_constant_width_cases():
    for tag, text in [('full', '印刷'), ('half', 'AB'), ('quarter', '..')]:
        face = 'Times New Roman' if tag == 'quarter' else 'ＭＳ 明朝'
        for start in range(4, 84, 10):
            rows = []
            for size in range(start, start + 10):
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="ＭＳ 明朝"/>'
                         f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                ppr = (f'<w:spacing w:line="1000" w:lineRule="exact"/><w:rPr>{props}</w:rPr>')
                rows.append(para(run(text, props), ppr))
            yield f'{tag}-{start}', package(''.join(rows))


def print_kana_feature_cases():
    for name, family in [('yu', '游明朝')]:
        for size in (21, 22, 24):
            for mask in range(16):
                enabled = mask & 1
                props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}" w:hint="eastAsia"/>'
                         f'<w:kern w:val="{2 if enabled else 0}"/><w:sz w:val="{size}"/>'
                         '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                if mask & 2:
                    props += ('<w14:ligatures xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"'
                              ' w14:val="standardContextual"/>')
                settings = ('<w:compat>' + ('<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>' if mask & 4 else '')
                            + '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
                            + ('<w:compatSetting w:name="enableOpenTypeFeatures" w:uri="http://schemas.microsoft.com/office/word" w:val="1"/>' if mask & 8 else '')
                            + '</w:compat>')
                ppr = ('<w:spacing w:line="480" w:lineRule="exact"/>' + f'<w:rPr>{props}</w:rPr>')
                rows = []
                for text in ('グマグマグマグマ', 'プログラミングマニュアル', 'キャラクターデザイン', 'アイウエオカキクケコ',
                             'メッセージカード', 'クリスマスツリー', 'フォントサイズ', 'チームワーク',
                             'かなとカナの文字間隔', '印刷テスト', '「あいうえお」の行', 'アーキテクチャ'):
                    rows.append(para(run(text, props), ppr))
                yield f'{name}-{size}-{mask}', package(''.join(rows), settings=settings)


def print_numbered_spacing_cases():
    numbering = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
    for name, face in [('cam', 'Cambria'), ('arial', 'Arial'), ('times', 'Times New Roman'), ('cal', 'Calibri')]:
        def properties(size):
            return (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                    f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
        body_style = properties(22)
        for nsize in (18, 22, 28):
            nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                    '<w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1)"/>'
                    '<w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="720"/></w:pPr>'
                    f'<w:rPr>{properties(nsize)}</w:rPr></w:lvl></w:abstractNum>'
                    '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
            for line in (180, 220, 222, 240, 259):
                rows = []
                for count in (1, 3, 5, 2):
                    ppr = (numbering + f'<w:spacing w:after="90" w:line="{line}" w:lineRule="auto"/>'
                           f'<w:ind w:left="720" w:hanging="720"/><w:rPr>{body_style}</w:rPr>')
                    text = '<w:br/>'.join(f'<w:t>Numbered item {i+1}</w:t>' for i in range(count))
                    rows.append(para(f'<w:r><w:rPr>{body_style}</w:rPr>{text}</w:r>', ppr))
                rows.append(para(run('End', body_style), f'<w:rPr>{body_style}</w:rPr>'))
                yield f'{name}-{nsize}-{line}', package(''.join(rows), numbering=nums)


def print_spacing_after_cases():
    for name, family in [('cam', 'Cambria'), ('arial', 'Arial'), ('ms', 'ＭＳ 明朝'), ('yu', '游明朝')]:
        for size in (21, 22):
            props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                     f'<w:sz w:val="{size}"/>')
            text = '本文の例' if name in ('ms', 'yu') else 'Test case'
            for rule, pitch in (('auto', 180), ('auto', 220), ('auto', 240), ('auto', 259), ('exact', 360), ('atLeast', 360)):
                body = []
                for after in (90, 90, 36, 0, 100, 60, 32, 54, 44, 86, 102, 20, 24, 1, 6, 54, 130, 115, 60, 0):
                    ppr = (f'<w:spacing w:after="{after}" w:line="{pitch}" w:lineRule="{rule}"/>'
                           f'<w:rPr>{props}</w:rPr>')
                    body.append(para(run(text, props), ppr))
                yield f'{name}-{size}-{rule.lower()}-{pitch}', package(''.join(body))


def table_hairline_cases():
    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
             '<w:sz w:val="21"/><w:lang w:eastAsia="ja-JP"/>')
    for source in ('cell', 'table'):
        for size in (0, 4, 8):
            for rule, pitch in (('auto', 240), ('exact', 360)):
                for margin in (0, 100, 135):
                    ppr = (f'<w:spacing w:line="{pitch}" w:lineRule="{rule}"/>'
                           f'<w:rPr>{props}</w:rPr>')
                    edges = ('top', 'left', 'bottom', 'right')
                    def borders(tag, names):
                        values = ''.join(f'<w:{name} w:val="single" w:sz="{size}" w:color="auto"/>' for name in names)
                        return f'<w:{tag}>{values}</w:{tag}>'
                    frame = borders('tblBorders', edges + ('insideH', 'insideV')) if source == 'table' else ''
                    local = borders('tcBorders', edges) if source == 'cell' else ''
                    pad = ''.join(f'<w:{edge} w:w="{margin}" w:type="dxa"/>' for edge in edges)
                    table = (f'<w:tbl><w:tblPr><w:tblW w:w="7000" w:type="dxa"/>{frame}'
                             f'<w:tblLayout w:type="fixed"/><w:tblCellMar>{pad}</w:tblCellMar></w:tblPr>'
                             '<w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="4000"/></w:tblGrid>')
                    for index in range(6):
                        table += '<w:tr>'
                        for width, text in ((3000, '見出し'), (4000, '複数行の例')):
                            content = para(run(text, props), ppr) * (1 + int(width == 4000 and index % 2 == 1))
                            table += (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>{local}</w:tcPr>'
                                      f'{content}</w:tc>')
                        table += '</w:tr>'
                    table += '</w:tbl>'
                    body = para(run('表の前', props), ppr) + table + para(run('表の後', props), ppr)
                    yield f'{source}-{size}-{rule}-{margin}', package(body)


def cell_position_cases():
    for key, face, size, text in (
        ('ms', 'ＭＳ 明朝', 21, '文字を配置'),
        ('yu', '游明朝', 25, '印刷例かな'),
        ('arial', 'Arial', 24, 'Tapestry 1'),
        ('times', 'Times New Roman', 21, 'Venture 2'),
    ):
        props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:eastAsia="ja-JP"/>')
        for rule, pitch in (('auto', 240), ('exact', 347)):
            for widths in ((3000, 4200), (3127, 4073)):
                for pad in (0, 108, 135):
                    yield f'{key}-{rule}-{widths[0]}-{pad}', _cell_baseline_example(
                        props, text, rule, pitch, widths, pad
                    )


def _cell_baseline_example(props, text, rule, pitch, widths, pad):
    spacing = (f'<w:spacing w:line="{pitch}" w:lineRule="{rule}"/>'
               f'<w:rPr>{props}</w:rPr>')
    grid = ''.join(f'<w:gridCol w:w="{width}"/>' for width in widths)
    edges = ''.join(f'<w:{edge} w:w="{pad}" w:type="dxa"/>' for edge in ('top', 'left', 'bottom', 'right'))
    table = ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/>'
             f'<w:tblLayout w:type="fixed"/><w:tblCellMar>{edges}</w:tblCellMar></w:tblPr>'
             f'<w:tblGrid>{grid}</w:tblGrid>')
    for align in ('left', 'center', 'right') * 2:
        ppr = f'<w:jc w:val="{align}"/>' + spacing
        table += '<w:tr>'
        for width, content in zip(widths, (run(text, props), run(text, props) + run(text, props + '<w:color w:val="226699"/>'))):
            table += (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                      f'{para(content, ppr)}</w:tc>')
        table += '</w:tr>'
    body = para(run(text, props), spacing) + table + '</w:tbl>' + para(run(text, props), spacing)
    return package(body)


def cell_rounding_cases():
    face = 'ＭＳ 明朝'
    props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
             '<w:sz w:val="21"/><w:lang w:eastAsia="ja-JP"/>')
    for pitch in (325, 327, 333, 345, 346, 347, 349, 353, 357, 361, 365, 371):
        for pad in (0, 79, 108, 135):
            widths = (3127, 4073)
            spacing = (f'<w:spacing w:line="{pitch}" w:lineRule="exact"/>'
                       f'<w:rPr>{props}</w:rPr>')
            grid = ''.join(f'<w:gridCol w:w="{width}"/>' for width in widths)
            edges = ''.join(f'<w:{edge} w:w="{pad}" w:type="dxa"/>' for edge in ('top', 'left', 'bottom', 'right'))
            table = ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/>'
                     f'<w:tblLayout w:type="fixed"/><w:tblCellMar>{edges}</w:tblCellMar></w:tblPr>'
                     f'<w:tblGrid>{grid}</w:tblGrid>')
            for index in range(18):
                table += '<w:tr>'
                for width, align in zip(widths, ('right', 'center')):
                    paragraph = para(run('文字' * (1 + index % 3), props), f'<w:jc w:val="{align}"/>' + spacing)
                    table += (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                              f'{paragraph}</w:tc>')
                table += '</w:tr>'
            body = para(run('前', props), spacing) + table + '</w:tbl>' + para(run('後', props), spacing)
            yield f'pitch-{pitch}-{pad}', package(body)


def enclosed_character_cases():
    for key, face in (('ms', 'ＭＳ 明朝'), ('gothic', 'ＭＳ ゴシック'), ('yu', '游明朝'), ('noto', 'Noto Sans JP')):
        for size in (18, 21, 24):
            props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="ja-JP" w:eastAsia="ja-JP"/>')
            spacing = f'<w:spacing w:line="240" w:lineRule="auto"/><w:jc w:val="left"/><w:rPr>{props}</w:rPr>'
            for kind, text in (('circled', '㉬㉭㉮㉯'), ('parentheses', '㈀㈁㈂㈃'), ('han', '㊤㊥㊦㊧'), ('digits', '①②③④')):
                items = '<w:br/>'.join(f'<w:t>{mark} 文字の配置</w:t>' for mark in text)
                content = f'<w:r><w:rPr>{props}</w:rPr>{items}</w:r>'
                body = (para(run('基準', props), spacing) + para(content, spacing)
                        + para(run('確認', props), spacing))
                yield f'{key}-{size}-{kind}', package(body)


def language_spacing_cases():
    fonts = '<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:cs="ＭＳ 明朝"/>'
    size = '<w:sz w:val="21"/>'
    langs = ('ja-JP', 'en-US', 'zh-CN', 'ko-KR')
    settings = ('<w:characterSpacingControl w:val="doNotCompress"/>'
                '<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for primary in langs:
        for east in langs:
            defaults = fonts + size + f'<w:lang w:val="{primary}" w:eastAsia="{east}"/>'
            for direct in ('inherit', 'ja-JP', 'en-US'):
                props = '' if direct == 'inherit' else f'<w:lang w:val="{direct}" w:eastAsia="{direct}"/>'
                body = ''
                for space in (None, 1, 0):
                    explicit = '' if space is None else f'<w:autoSpaceDE w:val="{space}"/><w:autoSpaceDN w:val="{space}"/>'
                    for text in ('漢字30行目', '本文ABC和文'):
                        body += para(run(text, props), explicit + '<w:jc w:val="left"/>')
                parts = package(body, settings=settings)
                styles = parts['word/styles.xml']
                rstart, rend = styles.index('<w:rPr>'), styles.index('</w:rPr>')
                parts['word/styles.xml'] = styles[:rstart] + '<w:rPr>' + defaults + styles[rend:]
                yield f'{primary}-{east}-{direct}'.lower(), parts


def gap_option_cases():
    fonts = '<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:cs="ＭＳ 明朝"/>'
    language = '<w:lang w:val="ja-JP" w:eastAsia="ja-JP" w:bidi="ja-JP"/>'
    settings = ('<w:defaultTabStop w:val="720"/><w:characterSpacingControl w:val="doNotCompress"/>'
                '<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for mask in range(32):
        defaults = (fonts if mask & 1 else '') + (language if mask & 2 else '')
        props = ('' if mask & 1 else fonts) + '<w:sz w:val="21"/>' + ('' if mask & 2 else language)
        mark = f'<w:rPr>{props}</w:rPr>' if mask & 4 else ''
        options = settings + ('<w:themeFontLang w:val="en-US" w:eastAsia="ja-JP"/>' if mask & 8 else '')
        body = ''
        for align in ('left', 'both'):
            ppr = f'<w:jc w:val="{align}"/>' + mark
            for text in ('本文中の番号を30行目に記載する。', '和文にABCと漢字を記載する。', '漢字90文字。'):
                body += para(run(text, props), ppr)
        parts = package(body, settings=options)
        styles = parts['word/styles.xml']
        if defaults:
            rstart, rend = styles.index('<w:rPr>'), styles.index('</w:rPr>')
            styles = styles[:rstart] + '<w:rPr>' + defaults + styles[rend:]
        if mask & 16:
            pstart, pend = styles.index('<w:pPr>'), styles.index('</w:pPr>')
            styles = styles[:pstart] + '<w:pPr><w:widowControl w:val="0"/><w:jc w:val="both"/>' + styles[pend:]
        parts['word/styles.xml'] = styles
        yield f'params-{mask}', parts


def forward_page_reference_cases():
    br = '<w:br w:type="page"/>'
    for location in ('run', 'split', 'paragraph', 'before'):
        for field in ('simple', 'complex', 'locked'):
            for numbering in ('decimal', 'lowerRoman', 'restart'):
                start = 9 if numbering == 'restart' else 1
                fmt = 'decimal' if numbering == 'restart' else numbering
                numerals = f'<w:pgNumType w:fmt="{fmt}" w:start="{start}"/>'
                def link(name):
                    instr = f' PAGEREF {name} \\h '
                    if field == 'simple':
                        return f'<w:fldSimple w:instr="{instr}">{run("7")}</w:fldSimple>'
                    lock = ' w:fldLock="true"' if field == 'locked' else ''
                    return (f'<w:r><w:fldChar w:fldCharType="begin"{lock}/></w:r>'
                            f'<w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r>'
                            '<w:r><w:fldChar w:fldCharType="separate"/></w:r>' + run('7')
                            + '<w:r><w:fldChar w:fldCharType="end"/></w:r>')
                def mark(index):
                    return (f'<w:bookmarkStart w:id="{index}" w:name="Item{index}"/>'
                            + run('Target') + f'<w:bookmarkEnd w:id="{index}"/>')
                body = para(run('First ') + mark(0))
                body += para(run('See ') + link('Item1') + run(' end'))
                body += para(run('Also ') + link('Item2') + run(' end'))
                for i in (1, 2):
                    if location == 'run':
                        body += para(f'<w:r><w:t>Next</w:t>{br}</w:r>' + mark(i))
                    elif location == 'split':
                        body += para(run('Next') + f'<w:r>{br}</w:r>' + mark(i))
                    elif location == 'paragraph':
                        body += para(run('Next') + f'<w:r>{br}</w:r>') + para(mark(i))
                    else:
                        body += para(run('Next')) + para(mark(i), '<w:pageBreakBefore/>')
                body += para(run('Back ') + link('Item0') + run(' end'))
                yield f'{location}-{field}-{numbering.lower()}', package(body, section(numerals))


def print_spacing_fraction_cases():
    for name, family in [('cam', 'Cambria'), ('arial', 'Arial'), ('ms', 'ＭＳ 明朝'), ('yu', '游明朝')]:
        for size in (21, 22):
            props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                     f'<w:sz w:val="{size}"/>')
            text = '本文の例' if name in ('ms', 'yu') else 'Test case'
            for rule, pitch in (('auto', 180), ('auto', 220), ('auto', 240), ('auto', 259), ('exact', 360), ('atLeast', 360)):
                body = []
                for after in (33, 33, 33, 33, 33, 33, 32, 54, 44, 86, 102, 20, 24, 1, 6, 54, 130, 115, 60, 0):
                    ppr = (f'<w:spacing w:afterLines="{after}" w:line="{pitch}" w:lineRule="{rule}"/>'
                           f'<w:rPr>{props}</w:rPr>')
                    body.append(para(run(text, props), ppr))
                yield f'{name}-{size}-{rule.lower()}-{pitch}', package(''.join(body))


def balanced_number_spacing_cases():
    for key, east in (('maru', 'HG丸ｺﾞｼｯｸM-PRO'), ('ms', 'ＭＳ 明朝'), ('gothic', 'ＭＳ ゴシック'), ('yu', '游明朝'), ('meiryo', 'メイリオ')):
        for name, latin in (('times', 'Times New Roman'), ('arial', 'Arial'), ('same', east)):
            props = (f'<w:rFonts w:ascii="{latin}" w:hAnsi="{latin}" w:eastAsia="{east}"/>'
                     '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for mode in (11,15):
                for balance in ('plain','balanced'):
                    feature = '<w:balanceSingleByteDoubleByteWidth/>' if balance == 'balanced' else ''
                    opts = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                            f'<w:compat>{feature}<w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                            f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                    body = ''
                    for override in ('', '<w:autoSpaceDN/>', '<w:autoSpaceDN w:val="0"/>'):
                        ppr = override + f'<w:spacing w:line="360" w:lineRule="exact"/><w:jc w:val="left"/><w:rPr>{props}</w:rPr>'
                        for text in ('第1条　例文', '73頁第88行の文字', '第2章第3項', '表A項目1', '30日以内', '漢1234字', '本文1段目2行目'):
                            body += para(run(text, props), ppr)
                    yield f'{key}-{name}-{mode}-{balance}', package(body,settings=opts)


def field_autospace_cases():
    face = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>'
            '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    def entry(text, kind):
        shown = run(text,face)
        if kind == 'plain':
            return shown
        if kind == 'hyperlink':
            return '<w:hyperlink w:anchor="Start">' + shown + '</w:hyperlink>'
        if kind == 'simple':
            return f'<w:fldSimple w:instr=" QUOTE &quot;{text}&quot; " w:fldLock="1">{shown}</w:fldSimple>'
        return ('<w:r><w:fldChar w:fldCharType="begin" w:fldLock="1"/></w:r>'
                f'<w:r><w:instrText xml:space="preserve"> QUOTE "{text}" </w:instrText></w:r>'
                '<w:r><w:fldChar w:fldCharType="separate"/></w:r>' + shown
                + '<w:r><w:fldChar w:fldCharType="end"/></w:r>')
    for mode in (11, 14, 15):
        for rule in ('current', 'word97'):
            for balance in ('regular','balance'):
                compat = '<w:useWord97LineBreakRules/>' if rule == 'word97' else ''
                if balance == 'balance':
                    compat += '<w:balanceSingleByteDoubleByteWidth/>'
                options = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                           f'<w:compat>{compat}<w:useFELayout/>'
                           f'<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                for kind in ('plain','hyperlink','simple','complex'):
                    body = para('<w:bookmarkStart w:id="2" w:name="Start"/>' + run('Heading',face) + '<w:bookmarkEnd w:id="2"/>')
                    for text in ('3','10','A','ABC','第1条','表B','1章','項2','条'):
                        content = run('例第',face) + entry(text,kind) + run('行目の3番',face)
                        body += para(content, '<w:spacing w:line="360" w:lineRule="exact"/><w:jc w:val="left"/>')
                    yield f'{kind}-{mode}-{rule}-{balance}', package(body,settings=options)


def grid_punctuation_cases():
    for family, east in (('mincho', 'ＭＳ 明朝'), ('gothic', 'ＭＳ ゴシック')):
        for size in (20,21):
            for kern in (0, 2):
                props = (f'<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="{east}"/>'
                         f'<w:kern w:val="{kern}"/><w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                for key, space in (('zero',0),('narrow',-4251),('wide',4096)):
                    final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="348" w:charSpace="{space}"/>')
                    for control in ('compressPunctuation','doNotCompress'):
                        opts = (f'<w:characterSpacingControl w:val="{control}"/>'
                                '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                                '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                        ppr = ('<w:spacing w:line="360" w:lineRule="exact"/>'
                               f'<w:jc w:val="left"/><w:rPr>{props}</w:rPr>')
                        body = ''
                        for pair in ('月火','。）','）、','、「','（「','（）','。、','）。','）（','。、）','。「）','」。「','。：','：（','：、','・・','・（','：：','、　','　「','　　','、A','B。','12'):
                            body += para(run('上下左右' + pair + '春夏秋冬' + pair + '終章',props), ppr)
                        yield f'{family}-{size}-k{kern}-{key}-{control.lower()}', package(body,final,settings=opts)


def hanging_spacing_cases():
    for size in (20,21,24):
        props = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for count in (12,28,38):
            for mode in (11,14,15):
                for rule in ('current','word97'):
                    flag = '<w:useWord97LineBreakRules/>' if rule == 'word97' else ''
                    opts = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                            f'<w:compat>{flag}<w:useFELayout/>'
                            f'<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                    body = ''
                    for more in (0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,19,20,22,24,26,28,30,32,35,40,52,66,75,88,91,98,99,100,101,102):
                        right = 9360 - size*10*count + more
                        ppr = (f'<w:ind w:right="{right}"/><w:spacing w:line="264" w:lineRule="exact"/>'
                               f'<w:jc w:val="both"/><w:rPr>{props}</w:rPr>')
                        text = '見本' + '文'*(count-3) + '。'
                        body += para(run(text,props),ppr)
                    yield f's{size}-n{count}-m{mode}-{rule}', package(body,settings=opts)


def inline_leading_cases():
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    group_ns = 'http://schemas.microsoft.com/office/word/2010/wordprocessingGroup'
    def graphic(i, height, kind, props):
        width = 1524000
        def child(x):
            return ('<wps:wsp><wps:cNvSpPr/><wps:spPr>'
                    f'<a:xfrm><a:off x="{x}" y="0"/><a:ext cx="{width//2}" cy="{height}"/></a:xfrm>'
                    '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
                    '<a:solidFill><a:srgbClr val="3B6E98"/></a:solidFill>'
                    '<a:ln><a:noFill/></a:ln></wps:spPr><wps:bodyPr/></wps:wsp>')
        part = child(0)
        ns = SHAPE_NS
        if kind == 'group':
            ns = group_ns
            part = ('<wpg:wgp><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm>'
                    f'<a:off x="0" y="0"/><a:ext cx="{width}" cy="{height}"/>'
                    f'<a:chOff x="0" y="0"/><a:chExt cx="{width}" cy="{height}"/></a:xfrm>'
                    f'</wpg:grpSpPr>{part}{child(width//2)}</wpg:wgp>')
        return (f'<w:r><w:rPr>{props}</w:rPr><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}" xmlns:wpg="{group_ns}">'
                '<wp:inline distT="0" distB="0" distL="0" distR="0">'
                f'<wp:extent cx="{width if kind == "group" else width//2}" cy="{height}"/>'
                '<wp:effectExtent l="0" t="0" r="0" b="0"/>'
                f'<wp:docPr id="{i}" name="Box {i}"/><wp:cNvGraphicFramePr/>'
                '<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
                f'<a:graphicData uri="{ns}">{part}</a:graphicData></a:graphic></wp:inline></w:drawing></w:r>')
    for kind in ('single','group'):
        for family in ('Calibri','Arial','Times New Roman'):
            for mixed in ('alone','space','text'):
                for setsize in (False,True):
                    props = f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}"/><w:sz w:val="22"/>'
                    body = ''
                    for i,(spacing,cy) in enumerate(((240,512445),(259,512445),(276,512445),(360,512445),
                                                     (259,1120140),(259,120015),(259,55330),(240,55330)),1):
                        mark = '<w:rPr>' + props + '</w:rPr>' if setsize else ''
                        ppr = f'<w:spacing w:after="0" w:line="{spacing}" w:lineRule="auto"/>{mark}'
                        obj = graphic(i,cy,kind,props)
                        if mixed!='alone':
                            obj += run('Side' if mixed=='text' else ' ',props)
                        body += para(obj,ppr)
                        body += para(run('Next text '+str(i),props),'<w:spacing w:after="0" w:line="240" w:lineRule="auto"/>'+mark)
                    opts = ('<w:compat><w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                    yield f'{kind}-{family.split()[0].lower()}-{mixed}-{int(setsize)}',package(body,settings=opts)


def overflow_spacing_cases():
    for size in (20,21,24):
        props = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for count in (12,28,38):
            for mode in (11,15):
                for rule in ('current','word97'):
                    flag = '<w:useWord97LineBreakRules/>' if rule == 'word97' else ''
                    opts = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                            f'<w:compat>{flag}<w:useFELayout/>'
                            f'<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                    body = ''
                    for more in (100,101,102,103,104,105,106,107,108,109,110,111,112,113,114,115,119,120,121,124,125,130,140,150,160,170,175,180,185,190,195,197,198,199,200,201):
                        right = 9360 - size*10*count + more
                        ppr = (f'<w:ind w:right="{right}"/><w:spacing w:line="264" w:lineRule="exact"/>'
                               f'<w:jc w:val="both"/><w:rPr>{props}</w:rPr>')
                        text = '見本' + '文'*(count-3) + '。'
                        body += para(run(text,props),ppr)
                    yield f's{size}-n{count}-m{mode}-{rule}', package(body,settings=opts)


def first_numbered_run_cases():
    numbering = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
    def props(face, size):
        return (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="ＭＳ 明朝"/>'
                f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    for family, face in [('arial','Arial'), ('times','Times New Roman')]:
        body_style = props(face,21)
        for size in (21, 24, 28):
            nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                    '<w:start w:val="1"/><w:numFmt w:val="decimal"/><w:suff w:val="nothing"/>'
                    '<w:lvlText w:val="Item %1."/><w:lvlJc w:val="left"/>'
                    '<w:pPr><w:ind w:left="0" w:hanging="0"/></w:pPr>'
                    f'<w:rPr>{props("Times New Roman", size)}</w:rPr></w:lvl></w:abstractNum>'
                    '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
            for kind, lead in [('plain',''), ('space','  '), ('visible','X ')]:
                for marked in (False, True):
                    body = ''
                    for n in (240, 259, 276):
                        for k in (1, 3):
                            mark = f'<w:rPr>{body_style}</w:rPr>' if marked else ''
                            ppr = numbering + f'<w:spacing w:after="120" w:line="{n}" w:lineRule="auto"/>' + mark
                            text = '<w:br/>'.join('<w:t>Numbered text</w:t>' for _ in range(k))
                            start = run(lead) if lead else ''
                            body += para(start + f'<w:r><w:rPr>{body_style}</w:rPr>{text}</w:r>', ppr)
                    body += para(run('End', body_style))
                    yield f'{family}-{size}-{kind}-{int(marked)}', package(body, numbering=nums)


def cjk_font_source_cases():
    for fname, family in [('times','Times New Roman'), ('cal','Calibri'), ('arial','Arial'), ('uni','Arial Unicode MS')]:
        for lang in ('en-US','ja-JP'):
            for source in ('default','language','ascii','hint','style','direct'):
                name = f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}" w:cs="{family}"/>'
                props = {'default':'', 'language':f'<w:lang w:val="en-US" w:eastAsia="{lang}"/>',
                         'ascii':f'<w:rFonts w:ascii="{family}"/>','hint':'<w:rFonts w:hint="eastAsia"/>',
                         'style':'', 'direct':name}[source]
                settings = ('<w:compat><w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                story = ''
                for i in range(6):
                    size = 20+i
                    rpr = props + f'<w:sz w:val="{size}"/>'
                    story += para(run('第百条の見本',rpr),f'<w:rPr>{rpr}</w:rPr>')
                parts = package(story, settings=settings)
                styles = parts['word/styles.xml'].replace('Times New Roman',family).replace('w:eastAsia="en-US"',f'w:eastAsia="{lang}"')
                if source == 'style':
                    styles = styles.replace('</w:style>',f'<w:rPr>{name}</w:rPr></w:style>')
                parts['word/styles.xml'] = styles
                yield f'{fname}-{lang[:2]}-{source}',parts


def latin_cjk_fallback_cases():
    for mode in (11, 15):
        for face, family in [('times','Times New Roman'), ('arial','Arial'), ('calibri','Calibri'), ('simsun','SimSun')]:
            for tag, locale in [('en','en-US'), ('ja','ja-JP'), ('zh','zh-CN')]:
                for source in ('default', 'direct'):
                    settings = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                    fonts = f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}" w:cs="{family}"/>'
                    language = f'<w:lang w:val="en-US" w:eastAsia="{locale}" w:bidi="ar-SA"/>'
                    props = fonts + language if source == 'direct' else ''
                    body = ''
                    for size in (21, 24):
                        rpr = (f'<w:sz w:val="{size}"/>' + props)
                        mark = f'<w:rPr>{rpr}</w:rPr>'
                        for t in ('次 001', '学問', '文書の校正', '表示見本', '印刷表記', 'A年B月C日', 'Next'):
                            body += para(run(t, rpr), mark)
                    parts = package(body, settings=settings)
                    if source == 'default':
                        parts['word/styles.xml'] = (parts['word/styles.xml']
                            .replace('Times New Roman', family).replace('w:eastAsia="en-US"', f'w:eastAsia="{locale}"'))
                    yield f'm{mode}-{face}-{tag}-{source}', parts


def _inline_shape(i, width, height, right, bottom, props):
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    return (f'<w:r><w:rPr>{props}</w:rPr><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
            '<wp:inline distT="0" distB="0" distL="0" distR="0">'
            f'<wp:extent cx="{width}" cy="{height}"/>'
            f'<wp:effectExtent l="0" t="0" r="{right}" b="{bottom}"/>'
            f'<wp:docPr id="{i}" name="Box {i}"/><wp:cNvGraphicFramePr/>'
            f'{shape_graphic("shape")}</wp:inline></w:drawing></w:r>')


_INLINE_SHAPE_SETTINGS = (
    '<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')


def inline_whitespace_cases():
    for edge in (0, 9525):
        for flow in ('body', 'header'):
            for label, tail in [('alone',''), ('space',' '), ('wide','　'), ('latin','T'), ('cjk','甲')]:
                for first in ('plain', 'break'):
                    props = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>'
                             '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                    mark = f'<w:rPr>{props}</w:rPr>'
                    body = ''
                    for i, h in enumerate((371527, 609600, 227870), 1):
                        lead = f'<w:r><w:rPr>{props}</w:rPr><w:cr/></w:r>' if first == 'break' else ''
                        text = run(tail, props) if tail else ''
                        body += para(lead + _inline_shape(i, 1219200, h, edge, edge, props) + text, mark)
                        body += para(run('後続の文章', props), mark)
                    content = lines(3, '次', mark)
                    if flow == 'header':
                        final = section(references=reference('header', 'rIdHeader'))
                        parts = package(content, final, settings=_INLINE_SHAPE_SETTINGS, stories={'rIdHeader':('header',body)})
                    else:
                        parts = package(body + content, settings=_INLINE_SHAPE_SETTINGS)
                    yield f'{flow}-{label}-{first}-e{edge}', parts


def inline_dimension_cases():
    # Sweep both sides of the half-twip boundary and the final EMU.
    for face, family in [('times', 'Times New Roman'), ('ms', 'ＭＳ 明朝')]:
        props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                 '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        mark = f'<w:rPr>{props}</w:rPr>'
        text = run('Test' if face == 'times' else '文字', props)
        for base in (280, 345):
            for rem in (0, 1, 63, 125, 250, 317, 318, 350, 400, 507, 553, 634):
                body = ''.join(
                    para(_inline_shape(i, 1219200, base * 635 + rem, 0, 0, props), mark)
                    + para(text, mark)
                    for i in range(1, 19))
                yield f'{face}-h{base}-r{rem}', package(body, settings=_INLINE_SHAPE_SETTINGS)


def inline_repeated_width_cases():
    props = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="Times New Roman"/>'
             '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    mark = f'<w:rPr>{props}</w:rPr>'
    for edge in (0, 300, 762, 1000, 1524, 2100):
        for rem in (0, 635, 1270, 1905):
            body = ''
            for i in range(1, 5):
                shapes = ''.join(_inline_shape(i * 5 + j, 304800 + rem, 280 * 635, edge, 0, props)
                                 for j in range(i))
                body += para(shapes + run('Side', props), mark)
                body += para(run('Test', props), mark)
            yield f'times-e{edge}-r{rem}', package(body, settings=_INLINE_SHAPE_SETTINGS)


def _ideographic_space_cases(sizes, prefixes):
    for size in sizes:
        props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:val="ja-JP" w:eastAsia="ja-JP"/>')
        for n, prefix in enumerate(prefixes):
            text = prefix + '項目の内容を毎年改めるものとする' * 3
            rows = ''
            for i in (0, 20, 40, 70, 95, 120, 140, 166):
                right = 9024 - (29 * size * 10 + i * size // 18)
                ppr = (f'<w:spacing w:line="360" w:lineRule="exact"/><w:ind w:right="{right}"/>'
                       f'<w:jc w:val="both"/><w:rPr>{props}</w:rPr>')
                rows += para(run(text, props), ppr)
            for mode in (14, 15):
                opts = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                        f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                yield f's{size}-n{n}-m{mode}', package(rows, settings=opts)


def first_number_cases():
    yield from _ideographic_space_cases((18, 20, 21, 24), ['２', '２　', '２　　'])


def interior_space_cases():
    yield from _ideographic_space_cases(
        (18, 20, 21), ['　', '　　', '日本　語', '項目　　　　例', '本文に　二つの　空白', 'あいうえお　前半　　末尾'])


def numbered_grid_cases():
    for size in (18, 20, 21, 24):
        for grid in (-1363, 0, 162, 420):
            final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="368" w:charSpace="{grid}"/>')
            props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="ja-JP" w:eastAsia="ja-JP"/>')
            for mode in ('full','circ','only','digit'):
                fmt = {'full':'decimalFullWidth','circ':'decimalEnclosedCircle','only':'decimalEnclosedCircle','digit':'decimal'}[mode]
                label = '%1' + ('' if mode == 'only' else '　')
                nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                        f'<w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:suff w:val="nothing"/>'
                        f'<w:lvlText w:val="{label}"/><w:lvlJc w:val="left"/>'
                        f'<w:pPr><w:ind w:left="376" w:hanging="173"/></w:pPr><w:rPr>{props}</w:rPr>'
                        '</w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
                opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                numbering = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
                body = ''.join(para(run('番号の後に続く本文の位置を調べる',props),
                    numbering + f'<w:ind w:left="{173 + dx}" w:hanging="173"/><w:rPr>{props}</w:rPr>')
                    for dx in (0,1,2,3,4,5,6,7,8,9,10,11,199,200,201,202,203,204))
                yield f'{mode}-s{size}-g{grid}', package(body, final, settings=opts, numbering=nums)


def numbered_tracking_cases():
    size = 21
    for spacing in (0, 5, 10, -5):
        for grid in (-1363, 0, 154):
            final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="368" w:charSpace="{grid}"/>')
            props = (f'<w:spacing w:val="{spacing}"/><w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="ja-JP" w:eastAsia="ja-JP"/>')
            for mode in ('full','circ','paren','digit'):
                fmt = {'full':'decimalFullWidth','circ':'decimalEnclosedCircle','paren':'decimal','digit':'decimal'}[mode]
                label = ('(%1)' if mode == 'paren' else '%1') + '　'
                nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                        f'<w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:suff w:val="nothing"/>'
                        f'<w:lvlText w:val="{label}"/><w:lvlJc w:val="left"/>'
                        f'<w:pPr><w:ind w:left="376" w:hanging="173"/></w:pPr><w:rPr>{props}</w:rPr>'
                        '</w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
                opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                numbering = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
                body = ''.join(para(run('本文の位置',props[props.index('<w:rFonts'):]),
                    numbering + f'<w:ind w:left="{173 + dx}" w:hanging="173"/><w:rPr>{props}</w:rPr>')
                    for dx in (0,1,2,3,4,5,6,7,8,9,10,11,199,200,201,202,203,204))
                yield f'{mode}-s{spacing}-g{grid}', package(body, final, settings=opts, numbering=nums)


def hint_slot_cases():
    for latin, face in [('cal','Calibri'),('arial','Arial'),('times','Times New Roman')]:
        for leading in ('symbol','word','digit','cjk'):
            for split in (False,True):
                for mode in (14,15):
                    opts = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                            f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/>'
                            '<w:compatSetting w:name="enableOpenTypeFeatures" w:uri="http://schemas.microsoft.com/office/word" w:val="1"/>'
                            '</w:compat>')
                    props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="ＭＳ ゴシック"/>'
                             '<w:kern w:val="2"/><w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                    starter = {'symbol':'●●','word':'AB','digit':'12','cjk':'資料'}[leading]
                    body=''
                    for mult in (240,288,360):
                        style=f'<w:spacing w:after="200" w:line="{mult}" w:lineRule="auto"/><w:rPr>{props}</w:rPr>'
                        mid='次の項目に関する資料や回答を提出する方法について調べるものとする'
                        for chunks in ([starter,mid,starter,mid], [mid,starter,mid], [starter,mid,mid], [mid,mid]):
                            text = ''.join(run(s,props)for s in chunks) if split else run(''.join(chunks),props)
                            body+=para(text + run('。', props.replace('w:rFonts ', 'w:rFonts w:hint="eastAsia" ')),style)
                    yield f'{latin}-{leading}-r{int(split)}-m{mode}',package(body,settings=opts)


def saved_grid_cases():
    for pitch in (100,292,360,427):
        for spacing in (None,0,-3426,256):
            chars = '' if spacing is None else f' w:charSpace="{spacing}"'
            for kind in (None,'default','lines'):
                attr = '' if kind is None else f' w:type="{kind}"'
                final=section(f'<w:docGrid{attr} w:linePitch="{pitch}"{chars}/>')
                props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                         '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                body=''
                for snap in ('','<w:snapToGrid/>','<w:snapToGrid w:val="0"/>'):
                    for repeat in (1,3):
                        body+=para(run('書式だけを保存した文書の行送りについて確認する。'*repeat,props),
                                   snap + f'<w:rPr>{props}</w:rPr>')
                yield f'{kind or "omitted"}-p{pitch}-s{spacing if spacing is not None else "none"}',package(body, final, settings=opts)


def preceding_float_cases():
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    opts = ('<w:compat><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for y in (80,134,160,176,182,190,230,310,400,468,495,540,660):
        anchor = (
            f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
            '<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" '
            'relativeHeight="10" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">'
            '<wp:simplePos x="0" y="0"/>'
            '<wp:positionH relativeFrom="page"><wp:posOffset>2844800</wp:posOffset></wp:positionH>'
            f'<wp:positionV relativeFrom="page"><wp:posOffset>{y * 12700}</wp:posOffset></wp:positionV>'
            '<wp:extent cx="1219200" cy="609600"/>'
            '<wp:wrapTopAndBottom/><wp:docPr id="1" name="Mark"/><wp:cNvGraphicFramePr/>'
            f'{shape_graphic("shape")}</wp:anchor></w:drawing></w:r>')
        props='<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/>'
        def rows(text, count):
            return ''.join(para(run(f'{text}{i:02d}', props), line) for i in range(count))
        for kind in ('lines','inline','tall'):
            if kind=='inline':
                middle = para(_inline_shape(2,180*12700,300*12700,0,0,props),f'<w:spacing w:after="0"/><w:rPr>{props}</w:rPr>')
            elif kind=='tall':
                middle = para(run('Tall', props),'<w:spacing w:line="6000" w:lineRule="exact"/>')
            else:
                middle = rows('Interior',17)
            for at in ('first','last'):
                text = run('Position', props)
                body = rows('Intro',6) + middle + rows('Caption',2)
                body += para((anchor+text if at=='first' else text+anchor), line)+rows('Tail',11)
                yield f'{kind}-{at}-{y}',package(body, settings=opts)


def oversized_sheet_cases():
    props = '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="20"/>'
    # Cross both A3 limits. Sample independent horizontal and vertical
    # positions throughout the page, including the half-unit frame tie.
    for w in (12960, 13920, 15480, 17800, 22600, 26400):
        for h in (23200, 23812, 24048, 24480, 24720, 26880, 30600):
            body = ''.join(
                para(
                    run('A', props),
                    '<w:spacing w:line="300" w:lineRule="exact"/>'
                    f'<w:ind w:left="{(i * 977) % (w - 3210)}"/>',
                )
                for i in range((h - 2880) // 300)
            )
            sheet = section(size=f'<w:pgSz w:w="{w}" w:h="{h}"/>')
            yield f'page-{w}-{h}', package(body, sheet)


def minimum_cell_baseline_cases():
    for key, face, size, text in (
        ('ms', 'ＭＳ 明朝', 21, '文字を配置'),
        ('sm', 'ＭＳ 明朝', 18, '配置結果'),
        ('yu', '游明朝', 25, '印刷例かな'),
        ('arial', 'Arial', 24, 'Tapestry 1'),
        ('times', 'Times New Roman', 21, 'Venture 2'),
    ):
        props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:eastAsia="ja-JP"/>')
        for pitch in (180, 240, 264, 300, 325, 347, 480):
            for pad in (0, 108):
                yield f'{key}-{pitch}-{pad}', _cell_baseline_example(
                    props, text, 'atLeast', pitch, (3000, 4200), pad
                )


def min_line_cases():
    """Accumulate the same minimum leading in body paragraphs and successive rows."""
    for key, face, size, text in (
        ('sm', 'ＭＳ 明朝', 18, '文字'),
        ('ms', 'ＭＳ 明朝', 21, '文字'),
        ('yu', '游明朝', 25, '文字'),
        ('cam', 'Cambria', 23, 'And'),
        ('me', 'メイリオ', 20, '文字'),
        ('go', 'ＭＳ ゴシック', 23, '文字'),
        ('ar', 'Arial', 24, 'Ten'),
        ('ti', 'Times New Roman', 21, 'Ten'),
    ):
        props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:eastAsia="ja-JP"/>')
        for bias in (0, 1, 3, 6):
            widths = (3127, 4073)
            grid = ''.join(f'<w:gridCol w:w="{width}"/>' for width in widths)
            table = ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/>'
                     '<w:tblLayout w:type="fixed"/></w:tblPr>'
                     f'<w:tblGrid>{grid}</w:tblGrid>')
            body = ''
            for pitch in range(290 + bias, 525, 9):
                spacing = (f'<w:spacing w:line="{pitch}" w:lineRule="atLeast"/>'
                           f'<w:rPr>{props}</w:rPr>')
                paragraph = para(run(text, props), spacing)
                body += paragraph
                table += '<w:tr>'
                for width in widths:
                    table += (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                              f'{paragraph}</w:tc>')
                table += '</w:tr>'
            final = section(size='<w:pgSz w:w="12960" w:h="30600"/>')
            yield f'{key}-r{bias}', package(body + table + '</w:tbl>', final)


_FIXED_CELL_FONT = (
    '<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/>'
    '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>'
)
_FIXED_CELL_SETTINGS = (
    '<w:characterSpacingControl w:val="compressPunctuation"/>'
    '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
    '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>'
)


def _fixed_cell_line(text, right, *, auto=False):
    spacing = '' if auto else '<w:autoSpaceDN w:val="0"/><w:autoSpaceDE w:val="0"/>'
    fmt = (f'{spacing}<w:ind w:right="{right}"/><w:spacing w:line="240" w:lineRule="exact"/>'
           f'<w:jc w:val="both"/><w:rPr>{_FIXED_CELL_FONT}</w:rPr>')
    return para(run(text, _FIXED_CELL_FONT), fmt)


def number_contraction_cases():
    """Two digits replace one cell without changing the last legal break."""
    final = section(size='<w:pgSz w:w="12960" w:h="24480"/>')
    for n in range(42, 50):
        for place in (0, 1, 3):
            positions = (1 if place == 3 else 19, 26, 10, 31)
            for latin in (0, 1, 2, 4):
                cells = list('春' * (n - 1) + '、')
                cells[15] = '、'
                if place:
                    cells[place] = '　'
                for index in positions[:latin]:
                    cells[index] = '12'
                text = ''.join(cells) + '次の行の説明です。'
                body = ''.join(_fixed_cell_line(text, 10080 - 210 * n + missing)
                               for missing in range(256, 327, 2))
                yield f'n{n}-s{place}-d{latin}', package(body, final, settings=_FIXED_CELL_SETTINGS)


def _cell_grid_section(grid, width, height):
    doc_grid = f'<w:docGrid w:type="linesAndChars" w:linePitch="240" w:charSpace="{grid}"/>'
    return section(doc_grid, size=f'<w:pgSz w:w="{width}" w:h="{height}"/>')


def grid_natural_cases():
    """Vary the parity of grid units and device dots independently."""
    for grid in (-4251, -3523, -2850, -1620, -1317, -860, -652, -300, -3,
                 0, 1, 159, 652, 860, 1025, 1620, 2594, 3523):
        for balanced in (False, True):
            settings = _FIXED_CELL_SETTINGS
            if not balanced:
                settings = settings.replace('<w:balanceSingleByteDoubleByteWidth/>', '')
            body = ''
            for n in (12, 30, 41):
                for pairs in (0, 1, 2):
                    cells = list('春' * n)
                    for i in range(pairs):
                        cells[2 + 3 * i] = '12'
                    for auto in (False, True):
                        spacing = '' if auto else '<w:autoSpaceDN w:val="0"/><w:autoSpaceDE w:val="0"/>'
                        fmt = (f'{spacing}<w:spacing w:line="240" w:lineRule="exact"/>'
                               f'<w:jc w:val="left"/><w:rPr>{_FIXED_CELL_FONT}</w:rPr>')
                        for end in ('春', '。'):
                            body += para(run(''.join(cells) + end, _FIXED_CELL_FONT), fmt)
            final = _cell_grid_section(grid, 15120, 18000)
            yield f'b{int(balanced)}-g{grid}', package(body, final, settings=settings)


def fixed_justify_cases():
    """Sweep the residual width of justified fixed-pitch lines."""
    for grid in (0, -4251, 1024):
        final = _cell_grid_section(grid, 12960, 24480)
        for n in (22, 37, 47):
            for kind in ('text', 'num', 'mixed', 'space'):
                cells = list('春' * n)
                if kind != 'text':
                    cells[4], cells[15] = '12', '21'
                if kind == 'space':
                    cells[1] = '　'
                text = ''.join(cells) + '次の行に続く'
                auto = kind == 'mixed'
                width = round((n + int(auto)) * (210 + 20 * grid / 4096))
                body = ''.join(_fixed_cell_line(text, 10080 - width - extra, auto=auto)
                               for extra in range(4, 184, 5))
                yield f'{kind}-n{n}-g{grid}', package(body, final, settings=_FIXED_CELL_SETTINGS)


def _digit_spacing_example(n, pairs, grid, offsets):
    cells = list('春' * n)
    for i in range(pairs):
        cells[2 + i * 3] = '12'
    text = ''.join(cells) + '次の行に続く'
    # Centre the sweep near the switch between spreading one fewer
    # cell and contracting the automatic spaces around the given pairs.
    pitch = 210 + 20 * grid / 4096
    shrink = pairs / 4
    stretch = pairs / 2 + (n - 1 - 2 * pairs) / 64
    centre = round((n + 1 + pairs / 2 - min(shrink, shrink / (stretch + shrink))) * pitch)
    body = ''.join(_fixed_cell_line(text, 10080 - centre - delta, auto=True) for delta in offsets)
    final = _cell_grid_section(grid, 12960, 25800)
    return f'n{n}-d{pairs}-g{grid}', package(body, final, settings=_FIXED_CELL_SETTINGS)


def automatic_squeeze_cases():
    """Vary the count and relative weight of automatic and ordinary gaps."""
    for grid in (0, -4251, 1024):
        lengths = (15, 25, 35, 45) if grid else (13, 15, 18, *range(20, 51, 3))
        for n in lengths:
            for pairs in (1, 2, 3, 4):
                yield _digit_spacing_example(n, pairs, grid, range(-22, 22))


def grid_fine_cases():
    """Balance half cells before doubling odd positive and negative grid values."""
    grids = (-4404, -4260, *range(-4255, -4245), -4224, -4097, -4096, -4095, -2048, -1591,
             *range(-5, 6), 157, 158, 159, 160, 1023, 1024, 1025, 4095, 4096, 4097)
    for grid in grids:
        for pairs in (1, 2, 4):
            yield _digit_spacing_example(36, pairs, grid, range(-91, -3, 2))


def grid_device_cases():
    """Exercise both sides of whole-dot transitions in the half-cell tracking."""
    for delta in (300, 652, 860, 1152, 1317, 1620, 1795, 2103, 2380, 2594, 2850, 3177, 3350, 3523, 3841):
        for grid in (-delta, delta):
            for pairs in (2, 4):
                yield _digit_spacing_example(36, pairs, grid, range(-91, -3, 2))


def print_tab_alignment_cases():
    opts = ('<w:defaultTabStop w:val="840"/>'
            '<w:compat><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    props = ('<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria" w:cs="Cambria"/>'
             '<w:b/><w:sz w:val="22"/><w:kern w:val="2"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    tab = '<w:r><w:tab/></w:r>'
    title = run('Winter 2.3 — Autumn View', props) + tab + run('Lake', props) + tab
    part = run('Over quiet hills an early May sun brings a clear view in daylight ', props)
    tail = run('Morning light on the water', props)
    end = section(size='<w:pgSz w:w="13880" w:h="28560"/>')
    for align in ('left', 'right', 'center'):
        for stops in ('default', 'custom'):
            declared = ('' if stops == 'default' else
                        '<w:tabs><w:tab w:val="left" w:pos="3360"/><w:tab w:val="left" w:pos="4200"/></w:tabs>')
            for cut in range(5):
                body = ''
                for width in range(7400 + cut, 10900, 200):
                    fmt = (declared + '<w:spacing w:line="240" w:lineRule="exact" w:after="0"/>'
                           f'<w:ind w:left="10" w:right="{11000 - width}" w:hanging="10"/>'
                           f'<w:jc w:val="{align}"/><w:rPr>{props}</w:rPr>')
                    body += para(title + part + title + tail, fmt)
                yield f'{align}-{stops}-{cut}', package(body, end, settings=opts)


def print_tab_word_cases():
    opts = ('<w:defaultTabStop w:val="840"/>'
            '<w:compat><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    props = ('<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria" w:cs="Cambria"/>'
             '<w:b/><w:sz w:val="22"/><w:kern w:val="2"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    tab = '<w:r><w:tab/></w:r>'
    title = run('Winter 2.3 — Autumn View', props) + tab + run('Lake', props) + tab
    part = run('Over quiet hills an early May sun brings a clear view in daylight ', props)
    tail = run('Morning light on the water', props)
    end = section(size='<w:pgSz w:w="13880" w:h="28560"/>')
    labels = ('*Winter', '(Winter)', '[Winter]', '"Winter"', "O'Neill", '10.25', 'book/info', 'April:', 'winter', 'Q3.1')
    for align in ('left', 'right', 'center'):
        for index, word in enumerate(labels):
            for kind in ('run', 'split'):
                opener = run(word + ' 2.3 — Autumn View', props)
                if kind == 'split':
                    opener = run(word[:1], props) + run(word[1:] + ' 2.3 — Autumn View', props)
                body = ''
                for width in range(9850, 11100, 50):
                    fmt = ('<w:spacing w:line="240" w:lineRule="exact" w:after="0"/>'
                           f'<w:ind w:left="10" w:right="{11000 - width}" w:hanging="10"/>'
                           f'<w:jc w:val="{align}"/><w:rPr>{props}</w:rPr>')
                    body += para(title + part + opener + tab + run('Lake', props) + tab + tail, fmt)
                yield f'{align}-w{index}-{kind}', package(body, end, settings=opts)


def print_merge_table_rule_cases():
    opts = ('<w:compat><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    font = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
            '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    ppr = (f'<w:spacing w:line="240" w:lineRule="exact" w:before="0" w:after="0"/><w:rPr>{font}</w:rPr>')
    for spans in (2, 3):
        for height in ('auto', 'min'):
            for thick, thin, default, om in ((8, 4, 8, 0), (8, 4, 8, 1), (8, 4, 8, 2), (8, 4, 8, 3), (8, 4, 4, 1), (8, 4, 4, 2), (8, 4, 4, 3), (8, 4, 12, 1), (8, 4, 12, 2), (8, 4, 12, 3), (6, 4, 6, 3), (12, 4, 0, 3)):
                rule = {'auto': '', 'min': ' w:hRule="atLeast"', 'implicit': '', 'exact': ' w:hRule="exact"'}[height]
                tr_height = f'<w:trHeight w:val="303"{rule}/>' if height != 'auto' else ''
                def edge(k, sz):
                    return f'<w:{k} w:val="single" w:sz="{sz}" w:color="222222"/>' if sz else f'<w:{k} w:val="nil"/>'
                def cell(value, span, upper, lower):
                    merger = {'head': '<w:vMerge w:val="restart"/>', 'body': '<w:vMerge/>', '': ''}[span]
                    inside = para(run(value, font), ppr) if value else '<w:p/>'
                    return (f'<w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/>{merger}<w:tcBorders>'
                            + ('' if span == 'body' else edge('top', upper))
                            + ('' if span == 'head' and om & 1 or span == 'body' and om & 2 else edge('bottom', lower)) + '</w:tcBorders></w:tcPr>' + inside + '</w:tc>')
                rows = ''
                for i in range(15):
                    pos = i % 5
                    start = pos == 1 and spans > 1
                    more = 1 < pos <= spans
                    first = cell('' if more else '春', 'head' if start else 'body' if more else '',
                                 0 if more else thick if pos == spans + 1 else thin, thick if (more or pos == 1) else thin)
                    last = cell('山の景色', '', thick if pos == spans + 1 else thin, thick if pos == spans else thin)
                    rows += f'<w:tr><w:trPr>{tr_height}</w:trPr>{first}{last}</w:tr>'
                table = ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                         '<w:tblBorders>' + edge('top', default) + edge('insideH', default) + edge('bottom', default) + '</w:tblBorders>'
                         '<w:tblCellMar><w:top w:w="63" w:type="dxa"/></w:tblCellMar></w:tblPr>'
                         '<w:tblGrid><w:gridCol w:w="3600"/><w:gridCol w:w="3600"/></w:tblGrid>' + rows + '</w:tbl>')
                yield f's{spans}-{height}-b{thick}-{thin}-d{default}-o{om}', package(table + para(run('秋の空', font), ppr), section(), settings=opts)


def print_symbol_grid_cases():
    for key, face in (('ms', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック')):
        for grid in (-2850, -923, -409, 0, 409, 923, 11900, 12288):
            for kind, text in (('circle', '○○春○夏○秋冬'), ('stars', '☆★日◇◆月△空'), ('arrows', '山←町→海↑空↓'), ('units', '曜℃山●木◎水※')):
                body = ''
                for size in (18, 20, 21, 22, 24, 28):
                    for track in (-13, -10, -5, 0, 3, 10):
                        props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                                 + f'<w:spacing w:val="{track}"/><w:sz w:val="{size}"/>'
                                   '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                        fmt = ('<w:autoSpaceDN w:val="0"/><w:autoSpaceDE w:val="0"/>'
                               '<w:spacing w:line="360" w:lineRule="exact"/>'
                               f'<w:jc w:val="right"/><w:rPr>{props}</w:rPr>')
                        body += para(run(text * 3 + '　' * 4, props), fmt)
                final = _cell_grid_section(grid, 17640, 22680)
                yield f'{key}-{kind}-g{grid}', package(body, final, settings=_FIXED_CELL_SETTINGS)


def print_float_indent_cases():
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    opts = ('<w:defaultTabStop w:val="840"/><w:compat><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    props = ('<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria" w:cs="Cambria"/>'
             '<w:sz w:val="22"/><w:b/><w:kern w:val="2"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    line = '<w:spacing w:line="240" w:lineRule="exact" w:after="0"/>'
    for x in (72, 85, 110, 133, 300):
        for y in (72,):
            anchor = (
                f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
                '<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" '
                'relativeHeight="10" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">'
                '<wp:simplePos x="0" y="0"/>'
                f'<wp:positionH relativeFrom="page"><wp:posOffset>{x * 12700}</wp:posOffset></wp:positionH>'
                f'<wp:positionV relativeFrom="page"><wp:posOffset>{y * 12700}</wp:posOffset></wp:positionV>'
                '<wp:extent cx="38100" cy="8128000"/>'
                '<wp:wrapSquare wrapText="bothSides"/><wp:docPr id="1" name="Mark"/><wp:cNvGraphicFramePr/>'
                f'{shape_graphic("shape")}</wp:anchor></w:drawing></w:r>')
            for align in ('left', 'center', 'right'):
                for kind in ('plain', 'tab'):
                    body = para(run('Start', props) + anchor, line)
                    for left in (0, 10, 120, 300, 640):
                        for delta in (0, 10, 120, 300, 640, -10, -120, -300):
                            attr = 'hanging' if delta >= 0 else 'firstLine'
                            fmt = (line + f'<w:ind w:left="{left}" w:right="120" w:{attr}="{abs(delta)}"/>'
                                   + f'<w:jc w:val="{align}"/><w:rPr>{props}</w:rPr>')
                            first = run('Early morning', props)
                            middle = '<w:r><w:tab/></w:r>' if kind == 'tab' else run(' ', props)
                            body += para(first + middle + run('Spring wind', props), fmt)
                    final = section(size='<w:pgSz w:w="13880" w:h="28560"/>')
                    yield f'x{x}-{align}-{kind}', package(body, final, settings=opts)


def print_symbol_classes():
    marks = '¢£§¨¬°±´¶×÷ΑαБЖ‐―‖‘’“”…′″℃№Å←→⇒∈∪≒≠≦∴■□★☆○●△◇※〒・（＋＝'
    for key, face in (('ms', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック')):
        for grid in (-4251, 4096, 9192):
            for track in (-10, 0, 10):
                body = ''
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}" w:hint="eastAsia"/>'
                         f'<w:spacing w:val="{track}"/><w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                fmt = ('<w:autoSpaceDN w:val="0"/><w:autoSpaceDE w:val="0"/>'
                       '<w:spacing w:line="300" w:lineRule="exact" w:after="0"/>'
                       f'<w:jc w:val="left"/><w:rPr>{props}</w:rPr>')
                for c in marks:
                    body += para(run('春' + c * 8 + '秋' + c * 10 + '冬', props), fmt)
                final = _cell_grid_section(grid, 17640, 22680)
                yield f'{key}-g{grid}-t{track}', package(body, final, settings=_FIXED_CELL_SETTINGS)


def print_toc_refresh_cases():
    styles = ''.join(
        f'<w:style w:type="paragraph" w:styleId="TOC{level}"><w:name w:val="toc {level}"/>'
        f'<w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="{(level - 1) * 240}"/></w:pPr></w:style>'
        for level in (1, 2))
    for container in ('body', 'sdt'):
        for state, attributes in (
                ('clean', ''), ('off', ' w:dirty="false"'),
                ('dirty', ' w:dirty="true"'), ('one', ' w:dirty="1"'),
                ('lock', ' w:dirty="true" w:fldLock="true"')):
            for content in ('empty', 'two', 'stale'):
                start = (f'<w:r><w:fldChar w:fldCharType="begin"{attributes}/></w:r>'
                         '<w:r><w:instrText xml:space="preserve"> TOC \\o "1-2" \\h \\z \\u </w:instrText></w:r>'
                         '<w:r><w:fldChar w:fldCharType="separate"/></w:r>')
                end = '<w:r><w:fldChar w:fldCharType="end"/></w:r>'
                if content == 'two':
                    toc = para(start) + para(end)
                else:
                    toc = para(start + (run('Cached') if content == 'stale' else '') + end)
                if container == 'sdt':
                    toc = f'<w:sdt><w:sdtPr/><w:sdtContent>{toc}</w:sdtContent></w:sdt>'
                body = para('Outline') + toc + para('Body')
                for label, level in (('Spring', 0), ('Summer', 1), ('Autumn', 0), ('Winter', 1)):
                    body += para(label, f'<w:outlineLvl w:val="{level}"/>')
                yield f'{container}-{state}-{content}', package(body, styles=styles)


def _print_merge_table(bands, pad, *, height=280, frame=0, inside=0, mode='none', top=None, mask=7, outer_top=0):
    """One three-row vertical merge beside cells with their own horizontal rules."""
    def edge(key, size):
        return f'<w:{key} w:val="single" w:sz="{size}" w:color="000000"/>' if size else ''

    def cell(i, merged):
        first = i == 0
        band = bands[i] if merged else 12 if i == 2 else 2
        span = ('<w:vMerge w:val="restart"/>' if first else '<w:vMerge/>') if merged else ''
        props = ('<w:tcW w:w="3600" w:type="dxa"/>' + span + '<w:tcBorders>'
                 + (edge('top', 2) if first or not merged else '') + edge('bottom', band) + '</w:tcBorders>')
        if mask & (1 if first and merged else 2 if merged else 4):
            standard = top is None and (first or not merged)
            upper = 80 if standard else top or 0
            lower = 80 if standard else pad
            props += (f'<w:tcMar><w:top w:w="{upper}" w:type="dxa"/>'
                      f'<w:bottom w:w="{lower}" w:type="dxa"/></w:tcMar>')
        label = 'A' if merged and first else '' if merged else 'BCD'[i]
        text = para(label, f'<w:spacing w:line="{height}" w:lineRule="exact"/>')
        return f'<w:tc><w:tcPr>{props}</w:tcPr>{text}</w:tc>'

    rows = ''.join(f'<w:tr>{cell(i, True)}{cell(i, False)}</w:tr>' for i in range(3))
    if mode in ('before', 'both'):
        rows = f'<w:tr>{cell(0, False)}{cell(0, False)}</w:tr>' + rows
    if mode in ('after', 'both'):
        rows += f'<w:tr>{cell(0, False)}{cell(0, False)}</w:tr>'
    rules = edge('top', outer_top) + edge('insideH', inside) + edge('bottom', frame)
    borders = f'<w:tblBorders>{rules}</w:tblBorders>' if rules else ''
    table = ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
             f'{borders}</w:tblPr><w:tblGrid><w:gridCol w:w="3600"/><w:gridCol w:w="3600"/></w:tblGrid>'
             f'{rows}</w:tbl>')
    return package(table + para('After'))


def print_merge_owner_cases():
    for pad in (0, 160):
        for rule in (2, 12, 24):
            for height in (272, 280):
                yield f'pad{pad}-b{rule}-h{height}', _print_merge_table((rule,) * 3, pad, height=height)


def print_merge_closing_cases():
    for pad in (0, 160):
        for frame in (0, 12):
            for rule, last in ((0, 0), (0, 2), (0, 24), (2, 0), (24, 0), (2, 24), (24, 2), (24, 24)):
                yield f'p{pad}-f{frame}-b{rule}-e{last}', _print_merge_table(
                    (12, rule, last), pad, frame=frame, inside=12)


def print_merge_frame_cases():
    for mode in ('none', 'before', 'after', 'both'):
        for frame in (0, 6, 16):
            for owner, rule in ((2, 2), (24, 24), (0, 0), (0, 24)):
                yield f'{mode}-f{frame}-o{owner}-b{rule}', _print_merge_table(
                    (owner, rule, rule), 80, frame=frame, inside=12, mode=mode, outer_top=frame)


def print_merge_padding_cases():
    # A bit each for the owner, continuations and adjacent ordinary cells.
    for mask in range(1, 8):
        for top in (0, 30, 80):
            for pad in (0, 30, 80):
                yield f'm{mask}-t{top}-b{pad}', _print_merge_table(
                    (0, 0, 0), pad, frame=12, inside=12, mode='both', top=top, mask=mask, outer_top=12)


def print_row_pitch_cases():
    for margin in (0, 63, 84):
        for height in range(290, 315):
            rows = ''
            for i in range(46):
                paragraph = para('Wind', '<w:spacing w:line="220" w:lineRule="exact"/>')
                rows += (f'<w:tr><w:trPr><w:trHeight w:val="{height}" w:hRule="exact"/></w:trPr>'
                         '<w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/></w:tcPr>'
                         f'{paragraph}</w:tc></w:tr>')
            table = ('<w:tbl><w:tblPr><w:tblW w:w="3600" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                     f'<w:tblCellMar><w:top w:w="{margin}" w:type="dxa"/></w:tblCellMar></w:tblPr>'
                     '<w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid>' + rows + '</w:tbl>')
            final = section(size='<w:pgSz w:w="12240" w:h="21000"/>')
            yield f't{margin}-h{height}', package(table + para('After'), final)


def print_merge_border_cases():
    opts = ('<w:compat><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    font = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
            '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    ppr = (f'<w:spacing w:line="240" w:lineRule="exact" w:before="0" w:after="0"/><w:rPr>{font}</w:rPr>')
    for spans in (1, 2, 3):
        for height in ('auto', 'min', 'implicit', 'exact'):
            for thick, thin in ((4, 4), (8, 4), (16, 4), (4, 12), (12, 0)):
                rule = {'auto': '', 'min': ' w:hRule="atLeast"', 'implicit': '', 'exact': ' w:hRule="exact"'}[height]
                tr_height = f'<w:trHeight w:val="303"{rule}/>' if height != 'auto' else ''
                def edge(k, sz):
                    return f'<w:{k} w:val="single" w:sz="{sz}" w:color="222222"/>' if sz else f'<w:{k} w:val="nil"/>'
                def cell(value, span, upper, lower):
                    merger = {'head': '<w:vMerge w:val="restart"/>', 'body': '<w:vMerge/>', '': ''}[span]
                    inside = para(run(value, font), ppr) if value else '<w:p/>'
                    return (f'<w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/>{merger}<w:tcBorders>'
                            + edge('top', upper) + edge('bottom', lower) + '</w:tcBorders></w:tcPr>' + inside + '</w:tc>')
                rows = ''
                for i in range(15):
                    pos = i % 5
                    start = pos == 1 and spans > 1
                    more = 1 < pos <= spans
                    first = cell('' if more else '春', 'head' if start else 'body' if more else '',
                                 0 if more else thick if pos == spans + 1 else thin, thick if (more or pos == 1) else thin)
                    last = cell('山の景色', '', thick if pos == spans + 1 else thin, thick if pos == spans else thin)
                    rows += f'<w:tr><w:trPr>{tr_height}</w:trPr>{first}{last}</w:tr>'
                table = ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                         '<w:tblCellMar><w:top w:w="63" w:type="dxa"/></w:tblCellMar></w:tblPr>'
                         '<w:tblGrid><w:gridCol w:w="3600"/><w:gridCol w:w="3600"/></w:tblGrid>' + rows + '</w:tbl>')
                yield f's{spans}-{height}-b{thick}-{thin}', package(table + para(run('秋の空', font), ppr), section(), settings=opts)


def _inline_group(i, width, height, props):
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS
    group = 'http://schemas.microsoft.com/office/word/2010/wordprocessingGroup'
    drawing = _inline_shape(i, width, height, 0, 0, props)
    dimensions = f'cx="{width}" cy="{height}"'
    graphic = (f'<a:graphicData uri="{group}"><wpg:wgp xmlns:wpg="{group}">'
               f'<wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext {dimensions}/>'
               f'<a:chOff x="0" y="0"/><a:chExt {dimensions}/></a:xfrm></wpg:grpSpPr>')
    return (drawing.replace(f'<a:graphicData uri="{SHAPE_NS}">', graphic)
            .replace('<wps:wsp>', f'<wps:wsp><wps:cNvPr id="{100+i}" name="Rectangle"/>')
            .replace('cx="1219200" cy="609600"', dimensions)
            .replace('</a:graphicData>', '</wpg:wgp></a:graphicData>'))

def _print_cell_drawings(group):
    for label, family in (('cal', 'Calibri'), ('tnr', 'Times New Roman'), ('ms', 'ＭＳ 明朝')):
        props = (f'<w:rFonts w:ascii="{family}" w:eastAsia="{family}" w:hAnsi="{family}"/>'
                 '<w:sz w:val="22"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for mult in (222, 240, 259, 288, 360, 480):
            for key, width in (('slim', 29947), ('wide', 152400)):
                for rule in ('plain', 'border'):
                    def cell(content, w, space):
                        edges = ''
                        if rule == 'border':
                            edges = ('<w:tcBorders><w:top w:val="single" w:sz="4"/>'
                                     '<w:bottom w:val="single" w:sz="4"/></w:tcBorders>')
                        fmt = (f'<w:spacing w:after="0" w:line="{space}" w:lineRule="auto"/>'
                               f'<w:rPr>{props}</w:rPr>')
                        return (f'<w:tc><w:tcPr><w:tcW w:type="dxa" w:w="{w}"/>{edges}</w:tcPr>'
                                + para(content, fmt) + '</w:tc>')
                    rows = ''
                    for i, height in enumerate((68580, 319405, 1005840, 45720, 608965, 620395, 609600), 1):
                        blank = (_inline_group(i, width, height, props) if group else
                                 _inline_shape(i, width, height, 0, 0, props))
                        text = run(f'Row {i}', props)
                        rows += ('<w:tr><w:trPr><w:trHeight w:val="303"/></w:trPr>'
                                 + cell(text, 3600, 240) + cell(blank, 105 if key == 'slim' else 1200, mult) + '</w:tr>')
                    col = 105 if key == 'slim' else 1200
                    table = ('<w:tbl><w:tblPr><w:tblLayout w:type="fixed"/><w:tblCellMar>'
                             '<w:left w:w="0" w:type="dxa"/><w:right w:w="33" w:type="dxa"/>'
                             f'</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="3600"/><w:gridCol w:w="{col}"/>'
                             '</w:tblGrid>' + rows + '</w:tbl>')
                    yield f'{label}-{mult}-{key}-{rule}', package(table + para('After'), settings=_INLINE_SHAPE_SETTINGS)


def print_cell_inline_cases():
    yield from _print_cell_drawings(False)


def print_cell_group_cases():
    yield from _print_cell_drawings(True)


def print_justified_japanese_cases():
    for name, family in (('yu','游ゴシック'),('ms','ＭＳ 明朝')):
        face = (f'<w:rFonts w:ascii="Century" w:eastAsia="{family}" w:hAnsi="Century"/>'
                '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for mode in (14,15):
            settings = ('<w:compat><w:noLeading/><w:doNotExpandShiftReturn/><w:compatSetting w:name="compatibilityMode" '
                        f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            for count in (23,35,36,40):
                for key in ('plain','stops','dots'):
                    line = list(('春秋夏冬'*11)[:count])
                    if key == 'stops':
                        line[count-11] = '、'
                    if key == 'dots':
                        for pos in (6,9,12):
                            line[pos]='・'
                        line[count-11] = '、'
                    body = ''
                    for delta in (0,1,2,3,4,7,10,13,16,20,23,24,27,29,30,31,32,33,34,35,36,37,38,40,42,44,48,56,60,70,80,90):
                        right = 8560 - 210 * count - delta
                        fmt = (f'<w:spacing w:before="0" w:after="0"/><w:ind w:left="1050" w:right="{right}"/>'
                               f'<w:jc w:val="both"/><w:rPr>{face}</w:rPr>')
                        body += para(run(''.join(line)+'山川海',face),fmt)
                    final = section('<w:docGrid w:type="lines" w:linePitch="360"/>',
                                    size='<w:pgSz w:w="11906" w:h="28744"/>',
                                    margins='<w:pgMar w:left="1620" w:right="676" w:top="1440" w:bottom="1440"/>')
                    yield f'{name}-{mode}-{count}-{key}', package(body,final,settings=settings)


def print_font_list_cases():
    for key, face in (('mincho','ＭＳ 明朝;MS Mincho'), ('gothic','ＭＳ ゴシック;MS Gothic'),
                      ('latin','Times New Roman;Times;serif'), ('arial','Arial;Calibri'),
                      ('pair','MS Mincho;ＭＳ 明朝'), ('space','MS Mincho; MS Gothic'),
                      ('unknown','名無明朝'), ('default','Jade Missing Face')):
        for scope in ('both','east','latin'):
            ascii_face = face if scope != 'east' else 'Century'
            east_face = face if scope != 'latin' else 'ＭＳ 明朝'
            props = (f'<w:rFonts w:ascii="{ascii_face}" w:hAnsi="{ascii_face}" w:eastAsia="{east_face}"/>'
                     '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for grid in (0,360):
                doc = section(properties=f'<w:docGrid w:type="lines" w:linePitch="{grid}"/>' if grid else '')
                body = ''.join(para(run(s,props), f'<w:rPr>{props}</w:rPr>')
                               for s in ('春の空に雲が浮かぶ','Red fox climbs','春の空 ＡＢＣ fox 12','五月の空は晴れ','ABC12345'))
                yield f'{key}-{scope}-g{grid}', package(body + para('End'),doc)


def print_missing_font_cases():
    for key, face in (('cal','Calibri;Arial'), ('verdana','Verdana;Arial'), ('cam','Cambria;Times New Roman'),
                      ('tnr','Times;serif'), ('mono','Courier New;Arial'), ('goth','MS Gothic;MS Mincho'),
                      ('us','Jade Placeholder'), ('zh','兰文书'), ('name','Jade明朝'),
                      ('full','ＡＢＣＤ'), ('kanji','書体'), ('latin2','Unknown;Arial')):
        for scope in ('both',):
            ascii_face = face if scope != 'east' else 'Century'
            east_face = face if scope != 'latin' else 'ＭＳ 明朝'
            props = (f'<w:rFonts w:ascii="{ascii_face}" w:hAnsi="{ascii_face}" w:eastAsia="{east_face}"/>'
                     '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for grid in (0,):
                doc = section(properties=f'<w:docGrid w:type="lines" w:linePitch="{grid}"/>' if grid else '')
                body = ''.join(para(run(s,props), f'<w:rPr>{props}</w:rPr>')
                               for s in ('春の空に雲が浮かぶ','Red fox climbs','春の空 ＡＢＣ fox 12','五月の空は晴れ','ABC12345'))
                yield f'{key}-{scope}-g{grid}', package(body + para('End'),doc)


def print_balanced_space_cases():
    opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, face in (('min','ＭＳ 明朝'),('go','ＭＳ ゴシック')):
        for pitch in (-792,0,792,4096):
            for balance in (0,1):
              for half in (20,21,22,24):
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/><w:b/>'
                         f'<w:sz w:val="{half}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                body = ''
                for prefix in ('日','日月','日月火','日月火1','12','東京12','五月日',''):
                    for sep in (' ', '  ', '　', '1 '):
                        body += para(run(prefix + sep + '木金土月火水木金土日月火水木金土日', props), f'<w:autoSpaceDN w:val="0"/><w:autoSpaceDE w:val="0"/><w:rPr>{props}</w:rPr>')
                final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="440" w:charSpace="{pitch}"/>',
                                size='<w:pgSz w:w="13300" w:h="25500"/>')
                yield f'{key}-g{pitch}-s{half}-b{balance}', package(body,final,settings=opts.replace('Width/>',f'Width w:val="{balance}"/>'))


def print_list_label_face_cases():
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, family in (('ms','ＭＳ 明朝'), ('yu','游ゴシック'), ('alias','ＭＳ　明朝'), ('meiryo','メイリオ')):
        for kind, label in (('paren','(%1)'), ('full','%1')):
            for size in (0, 18, 21, 28):
                font = (f'<w:rFonts w:ascii="Times New Roman" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                        + (f'<w:sz w:val="{size}"/>' if size else ''))
                ind = '<w:ind w:left="960" w:hanging="360"/>'
                numbering = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                             '<w:start w:val="1"/><w:numFmt w:val="decimalFullWidth"/><w:suff w:val="space"/>'
                             f'<w:lvlText w:val="{label}"/><w:lvlJc w:val="left"/><w:pPr>{ind}</w:pPr>'
                             f'<w:rPr>{font}</w:rPr></w:lvl></w:abstractNum>'
                             '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
                num = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
                ms = '<w:rFonts w:ascii="Times New Roman" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/><w:sz w:val="21"/>'
                plain = para(run('翌日', ms), f'<w:rPr>{ms}</w:rPr>')
                body = plain
                for text in ('春の空', '月が見える', '青い海', 'Hello', '川が流れる'):
                    body += para(run(text, ms), num + ind + f'<w:rPr>{ms}</w:rPr>') + plain
                for pitch in (0, 360):
                    sect = section(f'<w:docGrid w:type="lines" w:linePitch="{pitch}"/>' if pitch else '')
                    yield f'{key}-{kind}-s{size}-g{pitch}', package(body, sect, settings=settings, numbering=numbering)


def print_literal_number_cases():
    for family, latin in (('ms', 'ＭＳ 明朝'), ('tnr', 'Times New Roman'), ('century', 'Century')):
        props = (f'<w:rFonts w:ascii="{latin}" w:hAnsi="{latin}" w:eastAsia="ＭＳ 明朝"/>'
                 '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for mode in (14, 15):
            for balance in (0, 1):
                opts = (f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balance}"/><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" '
                        f'w:val="{mode}"/></w:compat>')
                for auto in (0, 1):
                    ppr = (f'<w:autoSpaceDN w:val="{auto}"/><w:autoSpaceDE w:val="{auto}"/>'
                           f'<w:rPr>{props}</w:rPr>')
                    body = ''
                    for head in ('1', '12', '2026', '(1)', '(54)', '1.', 'A'):
                        for space in ('', ' ', '  ', '　'):
                            body += para(run(head + space + '春の空に雲が浮かぶ', props), ppr)
                    for head in ('2', '(3)', '4.'):
                        body += para(run(head, props) + run(' ', props) + run('青い空', props), ppr)
                    final = section(size='<w:pgSz w:w="12240" w:h="21000"/>')
                    yield f'{family}-m{mode}-b{balance}-a{auto}', package(body, final, settings=opts)


def print_multiple_space_cases():
    for family, latin in (('cal', 'Calibri'), ('tnr', 'Times New Roman'), ('century', 'Century'), ('ar', 'Arial')):
        props = (f'<w:rFonts w:ascii="{latin}" w:hAnsi="{latin}" w:eastAsia="ＭＳ 明朝"/>'
                 '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for mode in (14, 15):
            for balance in (0, 1):
                opts = (f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balance}"/><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" '
                        f'w:val="{mode}"/></w:compat>')
                body = ''
                for lead, trail in (('1', '春'), ('a', '春'), ('春', '1'), ('春', '空'), ('1', '2'), ('a', 'b'), ('', '春'), ('', 'a')):
                    for width in (1, 2, 3, 5):
                        body += para(run(lead + ' ' * width + trail + '春空', props), f'<w:rPr>{props}</w:rPr>')
                final = section(size='<w:pgSz w:w="12240" w:h="21000"/>')
                yield f'{family}-m{mode}-b{balance}', package(body, final, settings=opts)


def print_bold_space_cases():
    opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, face in (('min','ＭＳ 明朝'),('go','ＭＳ ゴシック')):
        for pitch in (-792,0,792,4096):
            for half in (19,20,21,22,23,24,27,32):
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/><w:b/>'
                         f'<w:sz w:val="{half}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                body = ''
                for prefix in ('日','日月','日月火','日月火1','12','東京12','五月日',''):
                    for sep in (' ', '  ', '　', '1 '):
                        body += para(run(prefix + sep + '木金土月火水木金土日月火水木金土日', props), f'<w:rPr>{props}</w:rPr>')
                final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="440" w:charSpace="{pitch}"/>',
                                size='<w:pgSz w:w="13300" w:h="25500"/>')
                yield f'{key}-g{pitch}-s{half}', package(body,final,settings=opts)


def print_bold_auto_gap_cases():
    for key, face in (('min', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック')):
        for half in (19, 20, 21, 22, 24, 27, 32):
            props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/><w:b/>'
                     f'<w:sz w:val="{half}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            body = ''
            for token in ('1', 'A', '12', 'AB'):
                for left, right in (('', '春'), ('春', ''), ('春', '日'), ('青い空', '春の空')):
                    text = left + token + right
                    body += para(run(text * 5, props), f'<w:rPr>{props}</w:rPr>')
            for pitch in (-792, 0, 792, 4096):
                for balance in (0, 1):
                    opts = (f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balance}"/><w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" '
                            'w:val="15"/></w:compat>')
                    final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="440" w:charSpace="{pitch}"/>',
                                    size='<w:pgSz w:w="22000" w:h="18000"/>')
                    yield f'{key}-s{half}-g{pitch}-b{balance}', package(body, final, settings=opts)


def print_list_suffix_tracking_cases():
    opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for family, face in (('min', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック'), ('ar', 'Arial'), ('tnr', 'Times New Roman')):
        for size in (20, 21):
            body_style = (f'<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                          f'<w:sz w:val="{size}"/>')
            for grid in (0, 12288):
                final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="299" w:charSpace="{grid}"/>')
                for tracking in (-20, 0, 20):
                    mark_style = (f'<w:rFonts w:ascii="{face}" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                                  f'<w:spacing w:val="{tracking}"/><w:sz w:val="{size}"/>')
                    nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                            '<w:start w:val="7"/><w:numFmt w:val="decimal"/><w:suff w:val="space"/>'
                            '<w:lvlText w:val="%1."/><w:lvlJc w:val="left"/>'
                            f'<w:rPr>{mark_style}</w:rPr></w:lvl></w:abstractNum>'
                            '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
                    num = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
                    body = ''.join(para(run('春の空に白い雲', body_style), num +
                                        f'<w:ind w:left="{272 + d}" w:hanging="272"/><w:rPr>{body_style}</w:rPr>')
                                   for d in (0, 1, 2, 3, 4, 5, 100, 101, 102, 103, 104, 105))
                    yield f'{family}-s{size}-g{grid}-t{tracking}', package(body, final, numbering=nums, settings=opts)


def print_western_tab_cases():
    for key, family in (('cam', 'Cambria'), ('cal', 'Calibri'), ('tnr', 'Times New Roman')):
        props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                 '<w:sz w:val="20"/><w:lang w:val="fr-FR"/>')
        for mode in (14, 15):
            opts = ('<w:defaultTabStop w:val="840"/><w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            for kind in ('default', 'left', 'right', 'center'):
                stops = '' if kind == 'default' else f'<w:tabs><w:tab w:val="{kind}" w:pos="3750"/></w:tabs>'
                for split in (0, 1):
                    doc = section(size='<w:pgSz w:w="8640" w:h="26000"/>')
                    ppr = stops + f'<w:rPr>{props}</w:rPr>'
                    body = ''
                    for token in ('lumiere', 'lumière', 'ébéniste', 'Jardin', 'Märchen'):
                        for prefix in ('First stop ', 'A morning walk in the city ', 'Rain and snow throughout the day '):
                            text = token + ' et les couleurs du jardin en hiver'
                            left = run(prefix, props)
                            tab = f'<w:r><w:rPr>{props}</w:rPr><w:tab/></w:r>'
                            tail = (run(text[:3], props) + run(text[3:], props)) if split else run(text, props)
                            body += para(left + tab + tail, ppr)
                    yield f'{key}-m{mode}-{kind}-r{split}', package(body, doc, settings=opts)


def print_grid_cell_blank_cases():
    opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, face in (('min', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック')):
        style = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                 '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for gap in (-13, 0, 2, 20):
            content = ''
            for track in (-13, 0, 2, 20):
                for word in ('123', '春の空', '　花', '日'):
                    p = para(run(' ', style + f'<w:spacing w:val="{gap}"/>') +
                             run(word, style + f'<w:spacing w:val="{track}"/>'),
                             f'<w:spacing w:line="344" w:lineRule="exact"/><w:rPr>{style}</w:rPr>')
                    content += p
            for kind in ('body', 'table'):
                body = content if kind == 'body' else (
                    '<w:tbl><w:tblPr><w:tblW w:w="4200" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                    '<w:tblCellMar><w:left w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>'
                    '<w:tblGrid><w:gridCol w:w="4200"/></w:tblGrid><w:tr>'
                    '<w:tc><w:tcPr><w:tcW w:w="4200" w:type="dxa"/></w:tcPr>' + content +
                    '</w:tc></w:tr></w:tbl>' + para(''))
                for pitch in (0, 4096, 12288):
                    doc = section(f'<w:docGrid w:type="linesAndChars" w:charSpace="{pitch}" w:linePitch="299"/>')
                    yield f'{key}-t{gap}-{kind}-g{pitch}', package(body, doc, settings=opts)


def print_empty_list_cases():
    opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, face in (('min', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック'), ('cal', 'Calibri')):
        for size in (20, 21, 22):
            props = (f'<w:rFonts w:ascii="{face}" w:eastAsia="{face}" w:hAnsi="{face}"/>'
                     f'<w:sz w:val="{size}"/>')
            label = (f'<w:rFonts w:ascii="{face}" w:eastAsia="{face}" w:hAnsi="{face}"/>'
                     '<w:sz w:val="22"/>')
            nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                    '<w:start w:val="1"/><w:numFmt w:val="upperLetter"/><w:suff w:val="space"/>'
                    '<w:lvlText w:val="(%1)"/><w:lvlJc w:val="left"/>'
                    f'<w:rPr>{label}</w:rPr></w:lvl></w:abstractNum>'
                    '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
            num = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
            for kind, spacing in (('auto', ''), ('exact', '<w:spacing w:lineRule="exact" w:line="344"/>'),
                                  ('multiple', '<w:spacing w:lineRule="auto" w:line="288"/>')):
                for grid in (0, 1):
                    final = section('<w:docGrid w:type="linesAndChars" w:linePitch="299" w:charSpace="12288"/>' if grid else '')
                    body = ''.join(para('', num + spacing +
                                        f'<w:ind w:firstLine="{n*17}"/><w:rPr>{props}</w:rPr>') for n in range(19))
                    yield f'{key}-s{size}-{kind}-g{grid}', package(body, final, numbering=nums, settings=opts)


def print_grid_cell_cases():
    opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, face in (('min', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック'), ('mui', 'Meiryo UI')):
        for size in (20, 21):
            for tracking in (-13, 0, 2):
                props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                         f'<w:spacing w:val="{tracking}"/><w:sz w:val="{size}"/>'
                         '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                for align in ('left', 'center'):
                    body = ''
                    for word in ('春の花', '123', '風の色', 'ABC', '海に春風', '12345', '五月', 'W', '庭の雨', 'ABCの春', '12月の風'):
                        body += '<w:tr>'
                        for width in (1864, 2132, 2420):
                            ppr = ('<w:spacing w:line="344" w:lineRule="exact"/>'
                                   f'<w:jc w:val="{align}"/><w:rPr>{props}</w:rPr>')
                            content = para(run(word, props), ppr)
                            body += (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                                     f'{content}</w:tc>')
                        body += '</w:tr>'
                    table = ('<w:tbl><w:tblPr><w:tblW w:w="6416" w:type="dxa"/>'
                             '<w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid>'
                             '<w:gridCol w:w="1864"/><w:gridCol w:w="2132"/><w:gridCol w:w="2420"/>'
                             '</w:tblGrid>' + body + '</w:tbl>')
                    for pitch in (0, 162, 12288):
                        doc = section(f'<w:docGrid w:type="linesAndChars" w:charSpace="{pitch}" w:linePitch="299"/>')
                        yield f'{key}-s{size}-t{tracking}-{align}-g{pitch}', package(table + para(''), doc, settings=opts)


def print_first_line_chars_cases():
    for key, family in (('ms', 'ＭＳ 明朝'), ('cal', 'Calibri')):
        props = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                 '<w:sz w:val="21"/>')
        for tab in (0, 1):
            for left, hang in ((720, 720), (795, 795), (630, 450)):
                stops = f'<w:tabs><w:tab w:val="num" w:pos="{left}"/></w:tabs>' if tab else ''
                label, fmt = ('第%1章', 'decimalFullWidth') if key == 'ms' else ('(%1)', 'decimal')
                nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                        f'<w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{label}"/>'
                        f'<w:lvlJc w:val="left"/><w:pPr>{stops}<w:ind w:left="{left}" w:hanging="{hang}"/></w:pPr>'
                        f'<w:rPr>{props}</w:rPr></w:lvl></w:abstractNum>'
                        '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
                num = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
                body = ''
                for first in ('', 'firstLineChars="0"', 'firstLine="0"', 'firstLineChars="100"',
                              'firstLineChars="0" firstLine="0"', 'firstLineChars="0" firstLine="160"'):
                    for indent in ('', 'left="720"'):
                        attrs = ''.join(' w:' + a for a in (first + ' ' + indent).split())
                        ind = f'<w:ind{attrs}/>' if attrs else ''
                        ppr = num + '<w:spacing w:line="300" w:lineRule="exact"/>' + ind + f'<w:rPr>{props}</w:rPr>'
                        body += para(run('春の風と夏の雲' if key == 'ms' else 'Chapter title', props), ppr)
                for mode in (14, 15):
                    settings = ('<w:defaultTabStop w:val="851"/><w:compat><w:balanceSingleByteDoubleByteWidth/>'
                                '<w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                    for pitch in (0, -4301):
                        final = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="292" w:charSpace="{pitch}"/>')
                        name = f'{key}-l{left}-t{tab}-m{mode}-g{pitch}'
                        yield name, package(body, final, numbering=nums, settings=settings)


def print_counter_style_cases():
    def face(family, sz, bold=False):
        return (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{family}"/>'
                + ('<w:b/>' if bold else '') + f'<w:sz w:val="{sz}"/>')

    def piece(xml, props):
        return '<w:r>' + (f'<w:rPr>{props}</w:rPr>' if props else '') + xml + '</w:r>'

    sizes = (face('Calibri', 20), face('Cambria', 28), face('Arial', 32),
             face('Courier New', 36, True), face('Verdana', 25))
    for field_name in ('PAGE', 'NUMPAGES', 'SECTIONPAGES', 'SECTION'):
        for key, switch in (('live', ''), ('merge', ' \\* MERGEFORMAT'),
                            ('char', ' \\* CHARFORMAT'), ('lock', '')):
            body = ''
            lock = ' w:fldLock="1"' if key == 'lock' else ''
            for which in ('all', 'begin', 'name', 'separate', 'result', 'end', 'none'):
                fs = [fmt if which in ('all', label) else '' for fmt, label in zip(
                    sizes, ('begin', 'name', 'separate', 'result', 'end'))]
                code = (piece(f'<w:fldChar w:fldCharType="begin"{lock}/>', fs[0])
                        + piece(f'<w:instrText xml:space="preserve"> {field_name}{switch} </w:instrText>', fs[1])
                        + piece('<w:fldChar w:fldCharType="separate"/>', fs[2])
                        + run('3', fs[3]) + piece('<w:fldChar w:fldCharType="end"/>', fs[4]))
                body += para(code + run(' pass', face('Arial', 16)), '<w:spacing w:lineRule="auto" w:line="288"/>')
            for story in ('body', 'footer', 'header'):
                if story == 'body':
                    yield f'{field_name.lower()}-{key}-{story}', package(body)
                else:
                    part = story + '1'
                    doc = section(references=reference(story, part))
                    yield f'{field_name.lower()}-{key}-{story}', package(para('Body'), doc, stories={part: (story, body)})


def print_exact_after_cases():
    props = '<w:rFonts w:ascii="Cambria" w:hAnsi="Cambria"/><w:sz w:val="22"/>'
    body = run('X', props)
    values = (0, 0, 0, 1, 0, 12, 6, 5, 140, 140, 140, 140, 140, 140, 72, 2, 90, 66, 145, 0)
    for height in (240, 251, 259, 271, 285, 292, 295, 302, 303, 305, 310, 311, 312, 313,
                   314, 315, 316, 317, 318, 319, 320, 321, 322, 323, 324, 325, 326, 327,
                   328, 329, 330, 331, 332, 333, 334, 335, 336, 337, 338, 339, 340, 360, 373, 394):
        for mode in ('after', 'before', 'both'):
            paragraphs = []
            for i, gap in enumerate(values):
                before = gap if mode == 'before' else 0 if mode == 'after' else values[-1-i]
                after = gap if mode != 'before' else 0
                spec = (f'<w:spacing w:before="{before}" w:after="{after}" '
                        f'w:line="{height}" w:lineRule="exact"/><w:rPr>{props}</w:rPr>')
                paragraphs.append(para(body, spec))
            yield f'{mode}-{height}', package(''.join(paragraphs))


def mixed_exact_spacing(i, group):
    return (((group * 111 + i * 43 + 29) % 625) + 155,
            (group * 157 + i * 31 + 5) % 244 if (i + group) % 7 else 0,
            (group * 97 + i * 79 + 15) % 241 if (2 * i + group) % 5 else 0)


def print_mixed_exact_cases():
    for group in range(48):
        props = ('<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/>'
                 '<w:sz w:val="18"/>')
        body = ''
        for i in range(28):
            height, before, after = mixed_exact_spacing(i, group)
            spec = (f'<w:spacing w:before="{before}" w:after="{after}" '
                    f'w:line="{height}" w:lineRule="exact"/><w:rPr>{props}</w:rPr>')
            body += para(run('X', props), spec)
        yield f'g{group}', package(body, section(size='<w:pgSz w:w="12240" w:h="27000"/>'))


def print_punctuation_break_cases():
    for key, face in (('cam', 'Cambria'), ('cal', 'Calibri'), ('tm', 'Times New Roman')):
        props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}"/>'
                 '<w:sz w:val="22"/><w:kern w:val="2"/>')
        dots = props.replace('val="22"', 'val="18"')
        for width in (2300, 2700, 3400, 4000):
            for punct, label in (('.', 'dot'), (',', 'comma'), ('-', 'dash')):
                body = ''
                for count in (27, 35, 44, 57, 67):
                    for gap in (' ', '  ', ''):
                        text = run('Green River', props) + run(gap + punct * count + ' ', dots) + run('9', props)
                        body += para(text, '<w:spacing w:line="330" w:lineRule="exact" w:after="140"/>')
                opts = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                        'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                doc = section(size=f'<w:pgSz w:w="{width+2880}" w:h="24800"/>')
                yield f'{key}-w{width}-{label}', package(body, doc, settings=opts)


def print_near_margin_cases():
    for mode in (12, 14, 15):
        settings = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode"'
                    f' w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for kind in ('center',):
            for delta in (0, 1, 12, 23, 36, 51, 59, 60, 61, 64, 80, 101, 115, 120, 124, 144, 180, 201, 209, 210, 212, 216, 240, 300):
                stop = f'<w:tab w:val="{kind}" w:pos="{9360 - delta}"/>'
                props = f'<w:tabs>{stop}</w:tabs>'
                tab = '<w:r><w:tab/></w:r>'
                body = ''.join(para(run('Chapter') + tab + tail, props)
                               for tail in (run('1'), run('12'), run('12.5'), field('PAGE')))
                yield f'{mode}-{kind}-{delta}', package(body, settings=settings)


def print_manual_label_cases():
    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hint="eastAsia"/>'
             '<w:kern w:val="2"/><w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    page = section('<w:docGrid w:type="linesAndChars" w:linePitch="292" w:charSpace="-4251"/>',
                   size='<w:pgSz w:w="11907" w:h="16840"/>',
                   margins='<w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134" '
                           'w:header="851" w:footer="992" w:gutter="0"/>')
    for label, text, indent in (
            ('one', '２', 'w:left="189" w:hanging="189"'),
            ('long', '第１２章', 'w:left="189" w:hanging="189"'),
            ('latin', '(3)', 'w:left="463" w:hanging="284"'),
            ('chars', '(3)', 'w:leftChars="100" w:left="463" w:hangingChars="150" w:hanging="284"'),
            ('part', '(3)', 'w:leftChars="78" w:left="424" w:hangingChars="150" w:hanging="284"')):
        for gap, tail in (('pair', '  '), ('wide', '　'), ('single', ' ')):
            for split in (False, True):
                body = ''
                for lead in ('', '春の風（北）と秋の風、', '春が来る、風が吹く（南の道）そして、', '青い空の下、'):
                    for count in (24, 62):
                        intro = text + tail
                        title = (lead + '春夏秋冬' * 16)[:count]
                        pieces = (run(text, props) + run(tail, props.replace(' w:hint="eastAsia"', ''))
                                  + run(title, props)) if split else run(intro + title, props)
                        ppr = (f'<w:ind {indent}/><w:jc w:val="both"/>'
                               f'<w:spacing w:after="0" w:line="240" w:lineRule="auto"/><w:rPr>{props}</w:rPr>')
                        body += para(pieces, ppr)
                for balance in (0, 1):
                    opts = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                            f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balance}"/><w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode" '
                            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                    yield f'{label}-{gap}-s{int(split)}-b{balance}', package(body, page, settings=opts)


def _print_space_fit_cases(space, space_twips):
    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hint="eastAsia"/>'
             '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    for mode in ('compressPunctuation', 'doNotCompress'):
        for balance in (0, 1):
            for count in (1, 2, 3):
                for kind, title in (('full', '２'), ('digit', '2'), ('mixed', '(2)')):
                    opts = (f'<w:characterSpacingControl w:val="{mode}"/>'
                            f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balance}"/><w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode" '
                            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                    page = section(size='<w:pgSz w:w="12240" w:h="29800"/>',
                            margins='<w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" '
                                    'w:header="360" w:footer="360" w:gutter="0"/>')
                    p = []
                    for punct in (0,1,3):
                        start = title + space * count
                        text = start + '春、'*punct + ('春夏秋冬'*6)[:24-2*punct]
                        for delta in (2, 9, 16, 23, 26, 31, 37, 43, 49, 51, 61, 72, 83, 94, 105, 117, 129, 145, 168, 192):
                            desired = (200 if kind == 'full' else len(title) * 100) + space_twips * count + 20 * 200 - delta
                            ppr = (f'<w:ind w:right="{10800-desired}"/><w:jc w:val="both"/>'
                                   f'<w:spacing w:before="0" w:after="0" w:line="224" w:lineRule="exact"/><w:rPr>{props}</w:rPr>')
                            p.append(para(run(text, props), ppr))
                    yield f'{kind}-b{balance}-n{count}-{mode.lower()}', package(''.join(p), page, settings=opts)


def print_japanese_space_fit_cases():
    yield from _print_space_fit_cases(' ', 100)


def print_ideographic_fit_cases():
    yield from _print_space_fit_cases('　', 200)


def print_tab_punctuation_cases():
    tab = '<w:r><w:tab/></w:r>'
    props = ('<w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:eastAsia="Cambria"/>'
             '<w:b/><w:sz w:val="22"/><w:kern w:val="2"/>')
    dots = props.replace('<w:b/>', '').replace('val="22"', 'val="18"')
    opts = ('<w:defaultTabStop w:val="840"/><w:characterSpacingControl w:val="doNotCompress"/>'
            '<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for kind, prefix in (('single', run('Green', props)), ('double', run('Green', props) + tab + run('Now', props)),
                         ('many', run('Green River in Forest Road', props))):
        for positions, stops in (('default', ''), ('authored', '<w:tabs><w:tab w:val="left" w:pos="3360"/></w:tabs>')):
            for width in (4750,6400,8560,9760):
                for align in ('left','both'):
                    p = []
                    for punct in ('.', ',', '-'):
                        for count in (45,78,105,127,154,181,203,218):
                            ppr = (f'{stops}<w:ind w:left="680" w:hanging="680"/><w:jc w:val="{align}"/>'
                                   '<w:spacing w:line="259" w:lineRule="auto" w:after="112"/>')
                            text = prefix + tab + run('Information',props) + run(' '+punct*count,dots) + run('7',props)
                            p.append(para(text,ppr))
                    yield f'{kind}-{positions}-{align}-{width}', package(''.join(p),
                        section(size=f'<w:pgSz w:w="{width+2880}" w:h="31000"/>'), settings=opts)


def _print_drawing_gaps(kinds):
    """Alternate object-only paragraphs and text to expose cumulative Y drift."""
    page = section(size='<w:pgSz w:w="11906" w:h="31100"/>')
    def fmt(face, size):
        return (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                f'<w:sz w:val="{size}"/><w:kern w:val="2"/>')
    mark = fmt('Calibri', 22)
    for kind in kinds:
        for step in (240, 259, 265, 360):
            base = ('<w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/>'
                    '<w:basedOn w:val="Normal"/><w:pPr>'
                    f'<w:spacing w:after="160" w:line="{step}" w:lineRule="auto"/></w:pPr>'
                    f'<w:rPr>{mark}</w:rPr></w:style>')
            for props, face in (('auto', '<w:noProof/>'), ('cal', mark), ('cam', fmt('Cambria', 20))):
                for blank in (0, 1):
                    body = ''
                    for i in range(12):
                        height = (152400, 534924, 708752, 1267206)[i%4] + 37*i
                        if kind == 'raster':
                            obj = (f'<w:r><w:rPr>{face}</w:rPr><w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">'
                                   '<wp:inline distT="0" distB="0" distL="0" distR="0">'
                                   f'<wp:extent cx="1219200" cy="{height}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>'
                                   f'<wp:docPr id="{i+1}" name="Sample {i+1}"/><wp:cNvGraphicFramePr/>'
                                   '<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
                                   '<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">'
                                   '<pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">'
                                   '<pic:nvPicPr><pic:cNvPr id="0" name="Image"/><pic:cNvPicPr/></pic:nvPicPr>'
                                   '<pic:blipFill><a:blip r:embed="rImg"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>'
                                   f'<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1219200" cy="{height}"/></a:xfrm>'
                                   '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>'
                                   '</a:graphicData></a:graphic></wp:inline></w:drawing></w:r>')
                        elif kind == 'group':
                            obj = _inline_group(i+1, 1219200, height, face)
                        else:
                            obj = _inline_shape(i+1, 1219200, height, 0, 0, face)
                        body += para(obj, f'<w:pStyle w:val="Body"/><w:spacing w:after="{31+i*12}"/>')
                        if blank:
                            body += para(run(' ',fmt('Cambria', 20) + '<w:b/>'),
                                         '<w:pStyle w:val="Body"/><w:spacing w:after="43"/>')
                        for sz in (20, 22):
                            body += para(run('Item', fmt('Cambria', sz)),
                                '<w:pStyle w:val="Body"/><w:spacing w:line="265" w:lineRule="auto" w:after="81"/>')
                    yield f'{kind}-{props}-b{blank}-p{step}', package(body, page, styles=base, settings=_INLINE_SHAPE_SETTINGS)

def print_inline_object_gap_cases():
    yield from _print_drawing_gaps(('shape', 'group'))


def print_inline_raster_gap_cases():
    media = 'word/media/image1.png'
    seed = ROOT / 'public/fixtures/word-windows-mixed-picture-inline-inline-alternate-separate.docx'
    with ZipFile(seed) as archive:
        png = archive.read(media)
    for name, parts in _print_drawing_gaps(('raster',)):
        parts[media] = png
        key = 'word/_rels/document.xml.rels'
        parts[key] = parts[key].replace('</Relationships>', f'<Relationship Id="rImg" Type="{R}/image" Target="media/image1.png"/></Relationships>')
        key = '[Content_Types].xml'
        parts[key] = parts[key].replace('</Types>', '<Default Extension="png" ContentType="image/png"/></Types>')
        yield name, parts


def print_blank_page_fit_cases():
    opts = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    page = section(size='<w:pgSz w:w="11906" w:h="10480"/>')
    def fmt(face, size):
        return (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                f'<w:sz w:val="{size}"/><w:kern w:val="2"/>')
    mark = fmt('Calibri', 22)
    base = (f'<w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/>'
            f'<w:basedOn w:val="Normal"/><w:rPr>{mark}</w:rPr></w:style>')
    for blank, piece in (('empty', ''), ('space', ' '), ('double', '  '), ('letter', 'A')):
        for step in (240, 360, 480):
            for sz in (20,24):
                props = fmt('Cambria', sz) + '<w:b/>'
                body = ''
                for gap in range(190, 591, 25):
                    before = '<w:pageBreakBefore/>' if body else ''
                    top = (f'<w:pStyle w:val="Body"/>{before}'
                           f'<w:spacing w:line="{7600-gap}" w:lineRule="exact" w:after="0"/>')
                    body += para(run('Top',mark),top)
                    spacing = (f'<w:pStyle w:val="Body"/><w:spacing w:line="{step}" '
                               'w:lineRule="auto" w:after="43"/>')
                    body += para(run(piece, props) if piece else '', spacing)
                    body += para(run('Day', fmt('Cambria', 20)),
                                 '<w:pStyle w:val="Body"/><w:spacing w:line="265" '
                                 'w:lineRule="auto" w:after="0"/>')
                yield f'{blank}-s{sz}-p{step}', package(body, page, styles=base, settings=opts)


def _print_table_edges(alignments, kinds, sizes, dimensions, split=None):
    """Vary fractional printer-dot ties without changing the visible text."""
    page = section('<w:docGrid w:type="lines" w:linePitch="360"/>',
                   size='<w:pgSz w:w="11906" w:h="29500"/>',
                   margins='<w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" '
                           'w:header="851" w:footer="992" w:gutter="0"/>')
    opts = ('<w:characterSpacingControl w:val="doNotCompress"/>'
            '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" '
            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
             '<w:sz w:val="18"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    ppr = ('<w:spacing w:after="0" w:line="240" w:lineRule="auto"/><w:jc w:val="left"/>'
           f'<w:rPr>{props}</w:rPr>')

    def cell(text, width):
        return (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                + para(run(text, props), ppr) + '</w:tc>')

    for outer in alignments:
        for kind in kinds:
            for edge in sizes:
                if split is None:
                    edges = [(part, edge) for part in ('top', 'bottom', 'left', 'right', 'insideH', 'insideV')] if edge else []
                else:
                    inside, right = split(kind)
                    edges = [('left', edge), ('insideV', inside), ('right', right)]
                borders = ''.join(f'<w:{part} w:val="single" w:sz="{v}"/>' if v else f'<w:{part} w:val="nil"/>'
                                  for part, v in edges)
                body = ''
                for i in range(30):
                    indent, margin, col, width = dimensions(kind, i)
                    position = '' if indent is None else f'<w:tblInd w:w="{indent}" w:type="dxa"/>'
                    body += (f'<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:jc w:val="{outer}"/>{position}'
                             f'<w:tblBorders>{borders}</w:tblBorders><w:tblLayout w:type="fixed"/>'
                             f'<w:tblCellMar><w:left w:w="{margin}" w:type="dxa"/><w:right w:w="102" w:type="dxa"/>'
                             f'</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{col}"/><w:gridCol w:w="{width}"/>'
                             f'</w:tblGrid><w:tr>{cell("森", col)}{cell("春", width)}</w:tr></w:tbl>'
                             + para(run('秋', props), ppr))
                yield f'{outer}-s18-{kind}-b{edge}', package(body, page, settings=opts)


def print_table_origin_cases():
    def dimensions(kind, i):
        indent = 101 + (i if kind in ('indent', 'mixed') else 0)
        margin = 102 + (i if kind == 'margin' else 7*i % 30 if kind == 'mixed' else 0)
        col = 1455 + (i if kind == 'width' else 13*i % 30 if kind == 'mixed' else 0)
        return indent, margin, col, 5517
    return _print_table_edges(('left', 'center'), ('indent', 'margin', 'width', 'mixed'),
                              (0, 2, 4, 6, 8, 12), dimensions)


def print_table_frame_cases():
    def dimensions(kind, i):
        indent = 35 + (13*i % 31 if kind != 'margin' else 0)
        col = 1395 + (i if kind == 'inner' else 3*i % 31 if kind == 'margin' else 0)
        return indent, 91 + 19*i % 31, col, 5457 + 7*i % 31
    return _print_table_edges(('left', 'center', 'right'), ('inner', 'margin', 'outer'),
                              (0, 2, 4, 6, 8, 10), dimensions)


def print_split_rule_cases():
    def dimensions(kind, i):
        indent = 27 + 7*i % 29 if kind != 'nil' else None
        return indent, 82 + 23*i % 29, 1330 + 11*i % 29, 5353 + 3*i % 29

    def rules(kind):
        return (2 if kind in ('in', 'pair') else 4, 2 if kind in ('out', 'pair') else 4)
    return _print_table_edges(('left', 'center', 'right'), ('in', 'out', 'pair', 'nil'),
                              (0, 2, 4, 6), dimensions, rules)


def print_rule_width_cases():
    def dimensions(kind, i):
        return 23 + 3*i % 31, 82 + 17*i % 37, 1299 + 5*i % 43, 5349 + 11*i % 41

    def rules(kind):
        return (6 if kind in ('left', 'both') else 8, 6 if kind in ('right', 'both') else 8)
    return _print_table_edges(('left', 'center', 'right'), ('left', 'right', 'both', 'same'),
                              (0, 2, 4, 6), dimensions, rules)


def print_table_spread_cases():
    page = section('<w:docGrid w:type="lines" w:linePitch="360"/>',
                   size='<w:pgSz w:w="11906" w:h="29500"/>',
                   margins='<w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" '
                           'w:header="851" w:footer="992" w:gutter="0"/>')
    opts = ('<w:characterSpacingControl w:val="doNotCompress"/>'
            '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" '
            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for align in ('both','left'):
        for size in (18,21):
            props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            ppr = (f'<w:spacing w:after="0" w:line="240" w:lineRule="auto"/><w:jc w:val="{align}"/>'
                   f'<w:rPr>{props}</w:rPr>')
            for intro, title in (('basic',''), ('blank','１　'), ('half','第2章')):
                for edge in (0,2,4,8):
                    borders = ''.join(f'<w:{part} w:val="single" w:sz="{edge}"/>' for part in
                                      ('top','bottom','left','right','insideH','insideV')) if edge else ''
                    body = ''
                    for i in range(10):
                        width = 6679-17*i
                        def cell(content,w):
                            return (f'<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/></w:tcPr>'
                                    + para(run(content,props),ppr) + '</w:tc>')
                        label = cell('森',1455)
                        text = cell(title + '春夏秋冬'*21, width)
                        body += ('<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblInd w:w="101" w:type="dxa"/>'
                                 f'<w:tblBorders>{borders}</w:tblBorders><w:tblLayout w:type="fixed"/>'
                                 '<w:tblCellMar><w:left w:w="102" w:type="dxa"/><w:right w:w="102" w:type="dxa"/>'
                                 f'</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="1455"/><w:gridCol w:w="{width}"/>'
                                 f'</w:tblGrid><w:tr>{label}{text}</w:tr></w:tbl>' + para(run('秋', props),ppr))
                    yield f'{align}-s{size}-{intro}-b{edge}', package(body, page, settings=opts)


def print_tracking_edge_cases():
    page = section('<w:docGrid w:linePitch="360"/>',
                   size='<w:pgSz w:w="11907" w:h="30838"/>',
                   margins='<w:pgMar w:top="965" w:right="1627" w:bottom="1440" w:left="806" '
                           'w:header="640" w:footer="992" w:gutter="0"/>')
    face = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
            '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    for balance in (0,1):
        settings = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                    '<w:compat>' + ('<w:balanceSingleByteDoubleByteWidth/>' if balance else '') +
                    '<w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
        for length in (5, 6, 15, 40):
            for marker, lead, gap in [('plain', '', 0), ('half', ' ', 2), ('full', '　', 2)]:
                body = ''
                for tracking in range(-18, 19):
                    total = length * (200 + tracking*(1+balance))
                    if lead:
                        total += (100 if lead == ' ' else 200) + gap*(1+balance)
                    tail = ('春夏秋冬'*10)[:length]
                    first = run(lead, face+f'<w:spacing w:val="{gap}"/>') if lead else ''
                    last = run(tail, face+f'<w:spacing w:val="{tracking}"/>')
                    ppr = (f'<w:ind w:right="{9474-total}"/><w:jc w:val="left"/>'
                           '<w:adjustRightInd w:val="0"/><w:spacing w:line="260" w:lineRule="exact" w:after="0"/>'
                           f'<w:rPr>{face}</w:rPr>')
                    body += para(first + last,ppr)
                yield f'b{balance}-{marker}-n{length}', package(body,page,settings=settings)


def print_line_end_cases():
    page = section('<w:docGrid w:linePitch="360"/>',
                   size='<w:pgSz w:w="11907" w:h="30838"/>',
                   margins='<w:pgMar w:top="965" w:right="1627" w:bottom="1440" w:left="806" '
                           'w:header="640" w:footer="992" w:gutter="0"/>')
    for track, size in [(10,20), (-7,20), (0,21), (0,20), (0,22), (0,24)]:
        for balanced in (0,1):
            opts = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                    '<w:compat>' + ('<w:balanceSingleByteDoubleByteWidth/>' if balanced else '') +
                    '<w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
            fmt = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                   f'<w:sz w:val="{size}"/><w:spacing w:val="{track}"/>'
                   '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            pitch = size*10 + (balanced + 1)*track
            for align in ('left','both'):
                body = ''
                for length in range(31, min(47, 9460//pitch+1)):
                    for extra in (0,1,2,3,5,8):
                        tail = ('春夏秋冬'*12)[:length]
                        ppr = (f'<w:ind w:right="{9474-pitch*length-extra}"/><w:jc w:val="{align}"/>'
                               '<w:adjustRightInd w:val="0"/><w:spacing w:line="260" w:lineRule="exact" w:after="0"/>'
                               f'<w:rPr>{fmt}</w:rPr>')
                        body += para(run(tail,fmt),ppr)
                yield f'b{balanced}-{align}-t{track}-s{size}', package(body,page,settings=opts)


def print_cell_tracking_cases():
    opts = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
            '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" '
            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    face = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
            '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    mark = face.replace('val="20"', 'val="21"')
    for grid in (0, 12288):
        page = section(f'<w:docGrid w:type="linesAndChars" w:linePitch="299" w:charSpace="{grid}"/>',
                       size='<w:pgSz w:w="11907" w:h="29900"/>',
                       margins='<w:pgMar w:top="1418" w:right="1134" w:bottom="851" w:left="1474" '
                               'w:header="720" w:footer="720" w:gutter="0"/>')
        for align in ('left','both'):
            for spacing in (-13,-5,0,3):
                fmt = face + f'<w:spacing w:val="{spacing}"/>'
                for kind, bodytext in (('point','６．３４'),('comma','春、夏冬'),('open','春「夏冬')):
                    gap = grid // 4096 * 20
                    total = 100 + gap//2 + 4 + 5*(200 + gap + spacing*2)
                    body = ''
                    for d in (0, 1, 2, 3, 5, 8, 10, 12, 13, 14, 16, 20, 24, 28, 30, 36, 42, 48, 52, 56, 58, 59, 60, 61, 62, 64, 67, 71, 80, 90, 100, 110):
                        col = total + 26 - d
                        cell = run(' ',face+'<w:spacing w:val="2"/>') + run('　'+bodytext,fmt)
                        ppr = (f'<w:spacing w:line="344" w:lineRule="exact" w:after="0"/><w:jc w:val="{align}"/>'
                               f'<w:rPr>{mark}</w:rPr>')
                        borders = ''.join(f'<w:{part} w:val="single" w:sz="2"/>' for part in
                                          ('top','bottom','left','right','insideH','insideV'))
                        body += ('<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:jc w:val="center"/>'
                                 f'<w:tblBorders>{borders}</w:tblBorders><w:tblLayout w:type="fixed"/>'
                                 '<w:tblCellMar><w:left w:w="13" w:type="dxa"/><w:right w:w="13" w:type="dxa"/>'
                                 f'</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{col}"/></w:tblGrid>'
                                 f'<w:tr><w:trPr><w:jc w:val="center"/></w:trPr>'
                                 f'<w:tc><w:tcPr><w:tcW w:w="{col}" w:type="dxa"/></w:tcPr>'
                                 + para(cell,ppr)+'</w:tc></w:tr></w:tbl>' + para(run('空',face),ppr))
                    yield f'{align}-g{grid}-s{spacing}-{kind}', package(body,page,settings=opts)


def print_mixed_spaces_cases():
    page = section('<w:docGrid w:linePitch="360"/>',
                   size='<w:pgSz w:w="11907" w:h="30838"/>',
                   margins='<w:pgMar w:top="965" w:right="1627" w:bottom="1440" w:left="806" '
                           'w:header="640" w:footer="992" w:gutter="0"/>')
    for mode in (14, 15):
        settings = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                    '<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for family, font in (('cal', 'Calibri'), ('tnr', 'Times New Roman'), ('ar', 'Arial')):
            fmt = (f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="ＭＳ ゴシック"/>'
                   '<w:kern w:val="2"/><w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for key, word in (('lat', 'New River'), ('sym', '「New River」'), ('mid', '春 夏'), ('edge', '天 Day')):
                for on in (0, 1):
                    body = ''
                    for i in range(36):
                        indent = (630, 628, 510)[i%3]
                        gap = (i//3)*17
                        count = 7 + (i//3)%3
                        text = '春夏秋冬'*2 + word + ('森川山海'*count)[:27] + '秋冬春夏'*4
                        props = (f'<w:ind w:left="{indent}" w:right="{gap}"/><w:jc w:val="both"/>'
                                 f'<w:autoSpaceDE w:val="{on}"/><w:autoSpaceDN w:val="{on}"/>'
                                 '<w:adjustRightInd w:val="0"/><w:snapToGrid w:val="0"/>'
                                 '<w:spacing w:line="288" w:lineRule="auto" w:after="0"/>'
                                 f'<w:rPr>{fmt}</w:rPr>')
                        body += para(run(text, fmt), props)
                    yield f'{family}-m{mode}-{key}-a{on}', package(body, page, settings=settings)


def balanced_tracking_cases():
    for key, face in (('ms', 'ＭＳ 明朝'), ('go', 'ＭＳ ゴシック')):
        for grid in (-4251, -2850, -1591, -923, -792, -652, 0, 652, 923, 1620, 3523, 11900, 12288, 12500):
            for bold in (False, True):
                body = ''
                for size in (18, 20, 21, 22, 23, 24, 28):
                    for track in (-13, -10, -5, 0, 3, 10):
                        props = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                                 + ('<w:b/>' if bold else '')
                                 + f'<w:spacing w:val="{track}"/><w:sz w:val="{size}"/>'
                                   '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                        fmt = ('<w:autoSpaceDN w:val="0"/><w:autoSpaceDE w:val="0"/>'
                               '<w:spacing w:line="360" w:lineRule="exact"/>'
                               f'<w:jc w:val="left"/><w:rPr>{props}</w:rPr>')
                        body += para(run('春' * 13 + '1234567890' + '秋' * 8 + '12' + '夏' * 3, props), fmt)
                final = _cell_grid_section(grid, 17640, 22680)
                yield f'{key}-b{int(bold)}-g{grid}', package(body, final, settings=_FIXED_CELL_SETTINGS)


def print_boundary_step_cases():
    page = section(size='<w:pgSz w:w="11907" w:h="30838"/>',
                   margins='<w:pgMar w:top="1200" w:right="1111" w:bottom="1200" w:left="1125" '
                           'w:header="620" w:footer="680" w:gutter="0"/>')
    style = ('<w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:eastAsia="Cambria"/>'
             '<w:sz w:val="20"/>')
    ppr = ('<w:spacing w:line="285" w:lineRule="exact" w:after="0"/><w:jc w:val="left"/>'
           '<w:wordWrap/><w:widowControl w:val="0"/>' + f'<w:rPr>{style}</w:rPr>')
    for offset in (5,39,83,121,177,222,255,260,271,328,377,444,525,594):
        for mode in ('color','island'):
            body = ''
            for length in (1032,1032,1032,1032):
                text = ('LateWinterTapestryFirstDayAutumn'*40)[:length]
                cuts = [0, offset, length] if mode == 'color' else [0,offset,offset+20,length]
                parts = []
                for a,b in zip(cuts,cuts[1:]):
                    other = '<w:color w:val="112266"/>' if (a==0 if mode=='color' else a==offset) else ''
                    parts.append(run(text[a:b], style+other))
                body += para(''.join(parts),ppr)
            yield f'{mode}-x{offset}', package(body,page)


def printer_tie_cases():
    for size in (23, 46, 50, 69, 73):
        for off in (-32, 0):
            for mode in ('mixed', 'wide', 'all'):
                body = ''
                for gap in range(off, off + 32):
                    props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                             f'<w:sz w:val="{size}"/><w:spacing w:val="{gap}"/>'
                              '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                    fmt = ('<w:autoSpaceDN w:val="0"/><w:autoSpaceDE w:val="0"/>'
                           '<w:spacing w:line="760" w:lineRule="exact"/><w:jc w:val="left"/>')
                    text = {'mixed':'春夏秋冬' + '1234567890' + '夏'*6, 'wide':'春'*22, 'all':'1234567890'*3}[mode]
                    body += para(run(text, props), fmt)
                final = section(size='<w:pgSz w:w="21240" w:h="28980"/>')
                yield f'{mode}-s{size}-o{off}', package(body, final)


def print_char_indent_cases():
    for size in (18, 19, 20, 21, 22, 23, 24, 28):
        props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                 f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for kind in ('left', 'hang', 'first', 'sum'):
            for start in (0, 40, 160, 280):
                rows = []
                for count in range(start, start + 40):
                    spec = {
                        'left': f'w:leftChars="{count}"',
                        'hang': f'w:leftChars="{count}" w:hangingChars="85"',
                        'first': f'w:firstLineChars="{count}"',
                        'sum': f'w:leftChars="{count}" w:hangingChars="{300 - count}"',
                    }[kind]
                    ppr = (f'<w:spacing w:line="310" w:lineRule="exact"/><w:ind {spec}/>'
                           f'<w:jc w:val="left"/><w:rPr>{props}</w:rPr>')
                    rows.append(para(run('春夏秋冬', props) + '<w:r><w:br/></w:r>' + run('印刷位置', props), ppr))
                end = section(size='<w:pgSz w:w="12240" w:h="28560"/>')
                parts = package(''.join(rows), end, settings=_FIXED_CELL_SETTINGS)
                parts['word/styles.xml'] = parts['word/styles.xml'].replace(
                    '<w:name w:val="Normal"/>',
                    f'<w:name w:val="Normal"/><w:rPr><w:sz w:val="{size}"/></w:rPr>')
                yield f'{kind}-h{size}-i{start}', parts


def gap_float_cases():
    for start in range(10, 130, 10):
        body = ''
        for size in range(start, start + 10):
            props = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                     f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            fmt = '<w:spacing w:line="600" w:lineRule="exact"/><w:jc w:val="left"/>'
            for text in ('春夏', '12', '春夏秋冬', '月月'):
                body += para(run(text, props), fmt)
        final = section(size='<w:pgSz w:w="12240" w:h="28980"/>')
        yield f's{start}', package(body, final)


def print_wrapped_record_cases():
    page = section(size='<w:pgSz w:w="11907" w:h="30838"/>',
                   margins='<w:pgMar w:top="1200" w:right="1111" w:bottom="1200" w:left="1125" '
                           'w:header="620" w:footer="680" w:gutter="0"/>')
    for key, face, pattern in (('cal','Calibri','LateSpringSummerAutumnWinterLeaves'),
                               ('cam','Cambria','NightAndEveningFirstDaySunrise'),
                               ('min','ＭＳ 明朝','春夏秋冬花鳥風月山川日月')):
        for kern in (0, 1):
            style = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                     '<w:sz w:val="21"/>' + ('<w:kern w:val="2"/>' if kern else ''))
            ppr = ('<w:spacing w:line="285" w:lineRule="exact" w:after="0"/><w:jc w:val="left"/>'
                   '<w:wordWrap/><w:widowControl w:val="0"/>' + f'<w:rPr>{style}</w:rPr>')
            for mode in ('one', 'multi', 'short', 'color'):
                body = ''
                for length in (579, 541, 655, 793, 603):
                    text = (pattern * 80)[:length]
                    cuts = [0, length]
                    if mode == 'multi':
                        cuts = [0, 43, 299, 555, length] if length > 555 else [0, 43, 299, length]
                    if mode == 'short':
                        cuts = list(range(0, length, 13)) + [length]
                    if mode == 'color':
                        cuts = [0, 31, length]
                    parts = []
                    for a, b in zip(cuts, cuts[1:]):
                        other = '<w:color w:val="004488"/>' if mode == 'color' and not a else ''
                        parts.append(run(text[a:b], style + other))
                    body += para(''.join(parts),ppr)
                yield f'{key}-k{kern}-{mode}', package(body,page)


def printer_font_rounding_cases():
    import string
    for label,fam in [('arial','Arial'), ('times','Times New Roman'), ('cal','Calibri'),
                      ('cam','Cambria'), ('century','Century'), ('verdana','Verdana')]:
        for bold in (False,True):
            for size in (18, 23, 24, 25):
                props = (f'<w:rFonts w:ascii="{fam}" w:hAnsi="{fam}"/>'
                         + ('<w:b/>' if bold else '')
                         + f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
                opts = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                        'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                body = ''
                alphabet = string.ascii_letters + '0123456789+-'
                samples = ['Line 001', 'More text 0123', 'Second line', 'Quarterly report', 'ABC sample']
                samples += [''.join(alphabet[(i + j*7 + i*j*2) % len(alphabet)] for j in range(44))
                            for i in range(32)]
                for text in samples:
                    body += para(run(text,props),'<w:spacing w:line="300" w:lineRule="exact"/>')
                yield f'{label}-s{size}-b{int(bold)}',package(body,settings=opts)


def print_synthetic_century_cases():
    for size in (12, 16, 18, 20, 21, 22, 23, 24, 25, 28, 32, 36, 48, 64):
        for italic in (0,1):
            for bold in (0,1):
                style = ('<w:rFonts w:ascii="Century" w:hAnsi="Century"/>'
                         + ('<w:b/>' if bold else '') + ('<w:i/>' if italic else '')
                         + f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
                ppr = ('<w:spacing w:line="760" w:lineRule="exact" w:after="0"/><w:jc w:val="left"/>'
                       '<w:wordWrap/><w:widowControl w:val="0"/>' + f'<w:rPr>{style}</w:rPr>')
                body = ''
                for text in ('ABC Junior 9', 'Winter Afternoon', '35 51 5718', 'Daily payment', 'Three calls',
                             'abcd efg hij klmn', 'op qr st uv wx yz', 'ABCDEFGHIJKLMNOPQRSTUVWXYZ',
                             '012345678901234567890', 'A      qui    720', 'November 21, 2025', 'Test Stage On'):
                    body += para(run(text,style),ppr)
                page = section(size='<w:pgSz w:w="28800" w:h="21890"/>')
                yield f's{size}-b{bold}-i{italic}',package(body,page)


def print_script_record_cases():
    page = section(size='<w:pgSz w:w="11907" w:h="30838"/>',
                   margins='<w:pgMar w:top="1200" w:right="1111" w:bottom="1200" w:left="1125" '
                           'w:header="620" w:footer="680" w:gutter="0"/>')
    for face, size in (("ＭＳ 明朝", 21), ("ＭＳ ゴシック", 24)):
        for alternative in (0,1):
            latin = "Calibri" if alternative else face
            style = (f'<w:rFonts w:ascii="{latin}" w:hAnsi="{latin}" w:eastAsia="{face}"/>'
                     f'<w:sz w:val="{size}"/>')
            ppr = ('<w:spacing w:line="285" w:lineRule="exact" w:after="0"/><w:jc w:val="left"/>'
                   '<w:wordWrap/><w:widowControl w:val="0"/>' + f'<w:rPr>{style}</w:rPr>')
            for offset in (15, 150, 270, 455):
                body = ''
                jp = '春夏秋冬松竹梅月火水木金土日'
                en = 'LateWinterTapestryFirstDayAutumn'
                for pattern, insert in ((jp,'abcd'),(jp,'1234'),(jp,'    '),(jp,'　　'),
                                        (jp,'+-.,'),(jp,'１２３４'),(en,'春夏秋冬')):
                    text = (pattern*50)[:offset] + insert + (pattern*50)[:680-offset-len(insert)]
                    body += para(run(text,style),ppr)
                yield f's{size}-a{alternative}-r{offset}', package(body,page)


def print_word_break_cases():
    page = section(size='<w:pgSz w:w="8500" w:h="30800"/>',
                   margins='<w:pgMar w:top="1200" w:right="1230" w:bottom="1200" w:left="1350" '
                           'w:header="620" w:footer="680" w:gutter="0"/>')
    for key, face in (('min','ＭＳ 明朝'),('cal','Calibri')):
        style = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="ＭＳ 明朝"/>'
                 '<w:sz w:val="21"/>')
        for fe in (0,1):
            for mode in (14,15):
                opts = ('<w:compat>' + ('<w:useFELayout/>' if fe else '')
                         + '<w:compatSetting w:name="compatibilityMode" '
                         f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                for wrap in ('default','no','yes'):
                    ppr = ('<w:spacing w:line="285" w:lineRule="exact" w:after="0"/><w:jc w:val="left"/>'
                           + {'default':'','yes':'<w:wordWrap/>','no':'<w:wordWrap w:val="0"/>'}[wrap]
                           + '<w:widowControl w:val="0"/>' + f'<w:rPr>{style}</w:rPr>')
                    body = ''
                    e = 'LateSpringSummerAutumnWinterLeaves'
                    w = 'Morning Evening Afternoon Night '
                    for pattern in (e, e+' ', w, e+'-', e+'冬', w+'夏', '1234 ', '1234567890123春夏'):
                        body += para(run((pattern*120)[:531],style),ppr)
                    yield f'{key}-fe{fe}-m{mode}-{wrap}', package(body,page,settings=opts)


def print_mixed_word_wrap_cases():
    page = section(size='<w:pgSz w:w="11200" w:h="27600"/>',
                   margins='<w:pgMar w:top="1200" w:right="1100" w:bottom="1200" w:left="1100" '
                           'w:header="620" w:footer="680" w:gutter="0"/>')
    for key,face in (('min','ＭＳ 明朝'),('cal','Calibri')):
        style = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="ＭＳ 明朝"/>'
                 '<w:sz w:val="20"/>')
        for mode in (14,15):
            opts = ('<w:compat><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            for wrap in ('default','no','yes'):
                ppr = ('<w:spacing w:line="272" w:lineRule="exact" w:after="0"/><w:jc w:val="left"/>'
                       + {'default':'','yes':'<w:wordWrap/>','no':'<w:wordWrap w:val="0"/>'}[wrap]
                       + '<w:autoSpaceDE w:val="0"/><w:autoSpaceDN w:val="0"/>'
                       '<w:widowControl w:val="0"/>' + f'<w:rPr>{style}</w:rPr>')
                body = ''
                for text in ('春ABCDEF','春Summer','春123456','春AB CD','Spring Summer','春SpringSummer'):
                    for width in (544,622,714,828,1041):
                        prop = ppr + f'<w:ind w:right="{9000-width}"/>'
                        body += para(run(text,style),prop)
                yield f'{key}-m{mode}-{wrap}', package(body,page,settings=opts)


def print_proportional_japanese_cases():
    page = section(size='<w:pgSz w:w="11906" w:h="24740"/>',
                   margins='<w:pgMar w:top="930" w:right="1134" w:bottom="851" w:left="1134" '
                           'w:header="654" w:footer="720" w:gutter="0"/>')
    for key,face in (('pg','ＭＳ Ｐゴシック'),('pm','ＭＳ Ｐ明朝'),('mui','Meiryo UI'),
                     ('meiryo','メイリオ'),('min','ＭＳ 明朝'),('yumin','游明朝')):
        for bal in (0,1):
            for mode in (14,15):
                for method in ('compressPunctuation','doNotCompress'):
                    opts = (f'<w:characterSpacingControl w:val="{method}"/><w:compat>'
                            + ('<w:balanceSingleByteDoubleByteWidth/>' if bal else '')
                            + '<w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                            f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                    body = ''
                    for size in (21,20,22,24):
                        fmt = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" '
                               f'w:eastAsia="{face}" w:hint="eastAsia"/><w:sz w:val="{size}"/>'
                               '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                        for pattern in ('春夏秋冬花鳥風月','あいうえおやゆよさしすせそ',
                                        'アイウエオヤユヨサシスセソ','春の花と夏の海を巡る',
                                        '（春夏秋冬花鳥風月を巡る旅）','「春」、夏。北西部（初秋）'):
                            text = (pattern*4)[:29]
                            ppr = ('<w:jc w:val="left"/><w:autoSpaceDE w:val="0"/><w:autoSpaceDN w:val="0"/>'
                                   '<w:spacing w:line="348" w:lineRule="exact" w:after="0"/>'
                                   + f'<w:rPr>{fmt}</w:rPr>')
                            body += para(run(text,fmt),ppr)
                    yield f'{key}-m{mode}-b{bal}-{method[:3].lower()}',package(body,page,settings=opts)


def print_nested_merge_cases():
    opts = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    fmt = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
           '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')

    def line(text):
        return para(run(text,fmt) if text else '',
                    '<w:spacing w:before="0" w:after="0" w:line="260" w:lineRule="exact"/>'
                    f'<w:jc w:val="left"/><w:rPr>{fmt}</w:rPr>')

    def box(content, width, extra=''):
        return ('<w:tc><w:tcPr>' + f'<w:tcW w:w="{width}" w:type="dxa"/>' + extra
                + '</w:tcPr>' + content + '</w:tc>')

    def table(widths, rows, borders=''):
        return ('<w:tbl><w:tblPr>' + f'<w:tblW w:w="{sum(widths)}" w:type="dxa"/>' + borders
                + '<w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="100" w:type="dxa"/>'
                  '<w:right w:w="100" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>'
                + ''.join(f'<w:gridCol w:w="{w}"/>' for w in widths)
                + '</w:tblGrid>' + ''.join('<w:tr>' + row + '</w:tr>' for row in rows) + '</w:tbl>')

    for border in (0, 4):
        rules = '' if not border else ('<w:tblBorders>' + ''.join(
            f'<w:{side} w:val="single" w:sz="{border}" w:color="auto"/>'
            for side in ('top','left','bottom','right','insideH','insideV')) + '</w:tblBorders>')
        for align in ('top','center','bottom'):
            for count in (1,2,4):
                rows = []
                for span in (2,6):
                    for i in range(span):
                        merge = '<w:vMerge/>' if i else '<w:vMerge w:val="restart"/>'
                        content = line('') if i else ''.join(line(x) for x in '春夏秋冬'[:count])
                        rows.append(box(content, 3000, merge + f'<w:vAlign w:val="{align}"/>')
                                    + box(line('花鳥風月雪星'[i]), 3400))
                inner = table((3000,3400), rows, rules)
                for level in ('body', 'nested'):
                    frame = (inner if level == 'body' else
                             table((7200,), [box(line('空') + inner + line('光'),7200)]))
                    yield f'{level}-b{border}-{align}-l{count}', package(
                        line('前') + frame + line('後'), section(), settings=opts)


def print_page_record_cases():
    for key, face, pattern in (('cal','Calibri','LateSpringSummerAutumnWinterLeaves'),
                               ('cam','Cambria','NightAndEveningFirstDaySunrise'),
                               ('min','ＭＳ 明朝','春夏秋冬花鳥風月山川日月')):
        style = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                 '<w:sz w:val="21"/><w:kern w:val="0"/>')
        ppr = ('<w:spacing w:line="285" w:lineRule="exact" w:after="0"/><w:jc w:val="left"/>'
               '<w:wordWrap/><w:widowControl w:val="0"/>' + f'<w:rPr>{style}</w:rPr>')
        for mode in (14, 15):
            opts = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            for capacity in (5, 8, 11, 17, 12, 15, 21, 24):
                length = 1237 if capacity in (5, 8, 11, 17) else (1261 if key == 'min' else 2113)
                page = section(size=f'<w:pgSz w:w="11907" w:h="{2400+capacity*285+56}"/>',
                               margins='<w:pgMar w:top="1200" w:right="1111" w:bottom="1200" w:left="1125" '
                                       'w:header="620" w:footer="680" w:gutter="0"/>')
                body = para(run((pattern * 180)[:length],style),ppr) + para(run('End',style),ppr)
                yield f'{key}-h{capacity}-m{mode}', package(body,page,settings=opts)


def print_half_cell_stop_cases():
    page = section('<w:docGrid w:linePitch="286"/>',
                   size='<w:pgSz w:w="11906" w:h="30838"/>',
                   margins='<w:pgMar w:top="851" w:right="1134" w:bottom="851" w:left="1134" '
                           'w:header="851" w:footer="992" w:gutter="0"/>')
    opts = ('<w:characterSpacingControl w:val="compressPunctuation"/><w:compat>'
            '<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" '
            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for face, ascii_face in (('ms', 'ＭＳ 明朝'), ('tnr', 'Times New Roman')):
        for tracking in (0, 3, -3):
            fmt = (f'<w:rFonts w:ascii="{ascii_face}" w:hAnsi="{ascii_face}" '
                   'w:eastAsia="ＭＳ 明朝" w:hint="eastAsia"/>'
                   f'<w:spacing w:val="{tracking}"/><w:sz w:val="21"/>'
                   '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for stop, mark in (('comma', '、'), ('period', '。')):
                body = ''
                for num in ('1', '123', '12', '３', '12345'):
                    for delta in (0, 10, 21, 49, 77, 101, 105, 110, 138, 171, 207):
                        width = 210 + tracking * 2
                        count = 43 - ((len(num) + 1) // 2 if num.isascii() else 1)
                        half = 1 if num.isascii() and len(num) % 2 else 0
                        label = '２　春夏' + num + ('春夏秋冬花鳥風月' * 8)[:count - 5] + mark
                        delta += 9638 - 539 - width * 43 + half * width // 2
                        ppr = ('<w:ind w:left="718" w:hanging="179" '
                               f'w:right="{delta}"/><w:jc w:val="both"/>'
                               '<w:autoSpaceDE w:val="0"/><w:autoSpaceDN w:val="0"/>'
                               '<w:spacing w:line="292" w:lineRule="exact" w:after="0"/>'
                               f'<w:rPr>{fmt}</w:rPr>')
                        body += para(run(label, fmt), ppr)
                yield f'{face}-t{tracking}-{stop}', package(body, page, settings=opts)


def _nested_width_case(shape, fixed, grid, cell, pref, offsets=None, left_indent=0):
    fmt = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
           '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')

    def line(text):
        return para(run(text, fmt) if text else '',
                    '<w:spacing w:before="0" w:after="0" w:line="260" w:lineRule="exact"/>'
                    '<w:jc w:val="left"/>' + f'<w:rPr>{fmt}</w:rPr>')

    def box(content, width):
        return ('<w:tc><w:tcPr>' + f'<w:tcW w:w="{width}" w:type="dxa"/>'
                + '</w:tcPr>' + content + '</w:tc>')

    def table(widths, row, total, indent, margin, fixed):
        return ('<w:tbl><w:tblPr>' + f'<w:tblW w:w="{total}" w:type="dxa"/>'
                + f'<w:tblInd w:w="{indent}" w:type="dxa"/>'
                + ('<w:tblLayout w:type="fixed"/>' if fixed else '')
                + '<w:tblCellMar>' + f'<w:left w:w="{margin}" w:type="dxa"/>'
                + '<w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>'
                + ''.join(f'<w:gridCol w:w="{w}"/>' for w in widths)
                + '</w:tblGrid><w:tr>' + row + '</w:tr></w:tbl>')

    body = ''
    geometry = ([(True, 45, 64)] * len(offsets) if offsets else
                [(False, 0, 0), (True, 0, 0), (True, 45, 64), (True, 90, 120)])
    for i, (nested, pad, indent) in enumerate(geometry, 1):
        size = grid * 635
        drawing = (_inline_group(i, size, 406400, fmt) if shape == 'group' else
                   _inline_shape(i, size, 406400, 0, 0, fmt) if shape == 'inline' else '')
        left = para(drawing, f'<w:rPr>{fmt}</w:rPr>')
        right = line('春夏秋冬')
        if offsets:
            right = para('', f'<w:ind w:left="{left_indent}" w:right="{offsets[i - 1]}"/><w:rPr>{fmt}</w:rPr>')
        if nested:
            tail = 4335 if offsets else 4100
            inside = table((3600, tail), box(line('花鳥風月'), 3600)
                           + box(line('山川草木'), tail), 3600 + tail, indent, pad, False)
            right += inside
        right += line('後')
        body += table((grid, 8800), box(left, cell) + box(right, 8000),
                      pref, 0, 0, fixed) + line('次')
    return package(body, settings=_INLINE_SHAPE_SETTINGS)


def print_nested_width_cases():
    widths = (('equal', 48, 48, 8048), ('wide', 48, 114, 8114),
              ('auto', 48, 114, 0), ('large', 164, 260, 8260),
              ('shrink', 48, 114, 7800), ('grow', 48, 114, 8514))
    for shape in ('none', 'inline', 'group'):
        for fixed in (0, 1):
            for key, grid, cell, pref in widths:
                yield f'{shape}-f{fixed}-{key}', _nested_width_case(shape, fixed, grid, cell, pref)


def print_parent_autofit_cases():
    widths = (('base', 48, 114, 8114), ('minus', 48, 114, 8113),
              ('add', 48, 114, 8115), ('less', 48, 114, 8060),
              ('wide', 48, 200, 8200), ('gap', 48, 140, 8250),
              ('large', 154, 200, 8200), ('broad', 154, 200, 8199))
    offsets = (800, 7800, 8700, 8750, 8799, 8800, 8801, 8900)
    for shape in ('none', 'group'):
        for key, grid, cell, pref in widths:
            yield f'{shape}-f0-{key}', _nested_width_case(shape, 0, grid, cell, pref, offsets, -800)


def print_nested_indent_cases():
    offsets = (0, 7600, 7780, 7850, 7920, 7970, 7990, 8000, 8025, 8050, 8090, 8225)
    for shape in ('none', 'group'):
        for key, cell, pref in (('base', 114, 8114), ('wide', 200, 8200)):
            for left in (-800, 0, 150):
                yield f'{shape}-l{left}-{key}', _nested_width_case(shape, 0, 48, cell, pref, offsets, left)


def _floating_anchor_cases(columns):
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for x in ('default', 'page', 'text', 'margin'):
            for y in (('text', 'margin') if columns else ('default', 'page', 'text', 'margin')):
                anchors = (('' if x == 'default' else f' w:horzAnchor="{x}"')
                           + ('' if y == 'default' else f' w:vertAnchor="{y}"'))
                for offset in (10, 700 if columns else 3100):
                    table = ('<w:tbl><w:tblPr>' + f'<w:tblpPr{anchors} w:tblpX="{offset}" w:tblpY="2280"/>'
                             '<w:tblOverlap w:val="never"/><w:tblW w:w="3120" w:type="dxa"/>'
                             '<w:tblLayout w:type="fixed"/></w:tblPr>'
                             '<w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                             '<w:tr><w:trPr><w:trHeight w:val="720"/></w:trPr>'
                             '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                             + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                    body = lines(2, 'Above', line) + table + lines(2, 'Below', line)
                    if columns:
                        body = para('<w:r><w:br w:type="column"/></w:r>', line) + body
                        parts = package(body, section('<w:cols w:num="2" w:space="600"/>'), settings=settings)
                    else:
                        parts = package(body, settings=settings)
                    yield f'm{mode}-{x}-{y}-{offset}', parts


def floating_default_anchor_cases():
    yield from _floating_anchor_cases(False)


def floating_column_anchor_cases():
    yield from _floating_anchor_cases(True)


def floating_outer_edge_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for y, base in (('page', 14400), ('margin', 12960), ('text', 12240)):
            for rule in ('exact', 'atLeast'):
                for gap in (400, 360, 358, 110, 0, -400, -1600):
                    offset = base - gap
                    table = ('<w:tbl><w:tblPr>'
                             f'<w:tblpPr w:vertAnchor="{y}" w:horzAnchor="margin" w:tblpX="3840" w:tblpY="{offset}"/>'
                             '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                             '<w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                             f'<w:tr><w:trPr><w:trHeight w:val="360" w:hRule="{rule}"/></w:trPr>'
                             '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                             + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                    body = lines(2, 'Above', line) + table + lines(2, 'Below', line)
                    yield f'm{mode}-{y}-{rule.lower()}-{gap}', package(body, settings=settings)


def floating_sentinel_cases():
    line = '<w:spacing w:line="300" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for x in ('default', 'page', 'margin'):
            for left in (1440,):
                page = section('', margins=f'<w:pgMar w:left="{left}" w:top="1440" w:right="1440" w:bottom="1440"/>')
                anchor = '' if x == 'default' else f' w:horzAnchor="{x}"'
                for pad in (0, 10, 45):
                    body = ''
                    for i in range(16):
                        offset = (-4, -8, -12, -16, -20, -24, -28, -32, -36, -40, 0,
                                  'left', 'center', 'right', 'inside', 'outside')[i]
                        xpos = f'w:tblpX="{offset}"' if isinstance(offset, int) else f'w:tblpXSpec="{offset}"'
                        y = 1159 + i * 680
                        table = ('<w:tbl><w:tblPr>' + f'<w:tblpPr{anchor} w:vertAnchor="page" '
                                 f'{xpos} w:tblpY="{y}"/>'
                                 '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                                 f'<w:tblCellMar><w:left w:w="{pad}" w:type="dxa"/></w:tblCellMar>'
                                 '</w:tblPr><w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                                 '<w:tr><w:trPr><w:trHeight w:val="360"/></w:trPr>'
                                 '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                                 + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                        body += table + para('', line)
                    yield f'm{mode}-{x}-{left}-pad{pad}', package(body, page, settings=settings)


def floating_origin_cases():
    line = '<w:spacing w:line="300" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for x in ('page', 'margin'):
            for left in (730, 731, 732, 733, 734):
                page = section('', margins=f'<w:pgMar w:left="{left}" w:top="1440" w:right="1440" w:bottom="1440"/>')
                anchor = '' if x == 'default' else f' w:horzAnchor="{x}"'
                for pad in (0, 43, 104):
                    body = ''
                    for i in range(36):
                        offset = 3090 + i
                        y = 1040 + i * 366
                        table = ('<w:tbl><w:tblPr>' + f'<w:tblpPr{anchor} w:vertAnchor="page" '
                                 f'w:tblpX="{offset}" w:tblpY="{y}"/>'
                                 '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                                 f'<w:tblCellMar><w:left w:w="{pad}" w:type="dxa"/></w:tblCellMar>'
                                 '</w:tblPr><w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                                 '<w:tr><w:trPr><w:trHeight w:val="360"/></w:trPr>'
                                 '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                                 + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                        body += table + para('', line)
                    yield f'm{mode}-{x}-{left}-pad{pad}', package(body, page, settings=settings)


def floating_offset_cases():
    line = '<w:spacing w:line="300" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for x in ('default', 'page', 'text', 'margin'):
            for left in (1440, 737):
                page = section('', margins=f'<w:pgMar w:left="{left}" w:top="1440" w:right="1440" w:bottom="1440"/>')
                anchor = '' if x == 'default' else f' w:horzAnchor="{x}"'
                for pad in (0, 10, 45):
                    body = ''
                    for i in range(20):
                        offset = 3090 + i
                        y = 1159 + i * 680
                        table = ('<w:tbl><w:tblPr>' + f'<w:tblpPr{anchor} w:vertAnchor="page" '
                                 f'w:tblpX="{offset}" w:tblpY="{y}"/>'
                                 '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                                 f'<w:tblCellMar><w:left w:w="{pad}" w:type="dxa"/></w:tblCellMar>'
                                 '</w:tblPr><w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                                 '<w:tr><w:trPr><w:trHeight w:val="360"/></w:trPr>'
                                 '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                                 + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                        body += table + para('Top', line)
                    yield f'm{mode}-{x}-{left}-pad{pad}', package(body, page, settings=settings)


def floating_signed_vertical_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for y in ('page', 'margin', 'text'):
            for i, offset in enumerate((-2200, -650, -49, -24, -15, -6, -3, -1, 1, 2, 5, 6)):
                ypos = f'w:tblpY="{offset}"'
                table = ('<w:tbl><w:tblPr>'
                         f'<w:tblpPr w:vertAnchor="{y}" w:horzAnchor="margin" w:tblpX="3840" {ypos}/>'
                         '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                         '<w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                         '<w:tr><w:trPr><w:trHeight w:val="360" w:hRule="exact"/></w:trPr>'
                         '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                         + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                body = lines(2, 'Above', line) + table + lines(2, 'Below', line)
                yield f'm{mode}-{y}-i{i}', package(body, settings=settings)


def floating_facing_margin_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for top, bottom in ((1440, 1440), (720, 2160), (2880, 720)):
            page = section('', margins=f'<w:pgMar w:left="1440" w:top="{top}" w:right="1440" w:bottom="{bottom}"/>')
            for height in (360, 720, 1200):
                for offset in ('inside', 'outside'):
                    table = ('<w:tbl><w:tblPr>'
                             f'<w:tblpPr w:vertAnchor="margin" w:horzAnchor="margin" w:tblpX="3840" w:tblpYSpec="{offset}"/>'
                             '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                             '<w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                             f'<w:tr><w:trPr><w:trHeight w:val="{height}" w:hRule="exact"/></w:trPr>'
                             '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                             + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                    body = lines(2, 'Above', line) + table + lines(2, 'Below', line)
                    body += para('Next', '<w:pageBreakBefore/>' + line) + body
                    yield f'm{mode}-t{top}-h{height}-{offset}', package(body, page, settings=settings)


def floating_signed_offset_cases():
    line = '<w:spacing w:line="300" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for x in ('text', 'margin'):
            for left in (1440, 737):
                page = section('', margins=f'<w:pgMar w:left="{left}" w:top="1440" w:right="1440" w:bottom="1440"/>')
                anchor = '' if x == 'default' else f' w:horzAnchor="{x}"'
                for pad in (0, 45):
                    body = ''
                    for i in range(20):
                        offset = (-25, -24, -23, -20, -18, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 10, 24)[i]
                        y = 1159 + i * 680
                        table = ('<w:tbl><w:tblPr>' + f'<w:tblpPr{anchor} w:vertAnchor="margin" '
                                 f'w:tblpX="{offset}" w:tblpY="{y}"/>'
                                 '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                                 f'<w:tblCellMar><w:left w:w="{pad}" w:type="dxa"/></w:tblCellMar>'
                                 '</w:tblPr><w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                                 '<w:tr><w:trPr><w:trHeight w:val="360"/></w:trPr>'
                                 '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                                 + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                        body += table + para('', line)
                    yield f'm{mode}-{x}-{left}-pad{pad}', package(body, page, settings=settings)


def _mixed_print_symbols(toggle):
    page = section('<w:docGrid w:linePitch="360"/>',
                   size='<w:pgSz w:w="11907" w:h="30838"/>',
                   margins='<w:pgMar w:top="965" w:right="1627" w:bottom="1440" w:left="805" '
                           'w:header="640" w:footer="992" w:gutter="0"/>')
    for mode in (14, 15):
        features = ('<w:compatSetting w:name="enableOpenTypeFeatures" w:uri="http://schemas.microsoft.com/office/word" '
                    f'w:val="{int(mode == 14)}"/>') if toggle else ''
        settings = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                    '<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/>'
                    f'{features}</w:compat>')
        for family, font in (('cal', 'Calibri'), ('tnr', 'Times New Roman')):
            fmt = (f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="ＭＳ ゴシック"/>'
                   '<w:kern w:val="2"/><w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for key, middle in (('black', '●●'), ('digits', '12'), ('single', '3'), ('blank', ' ●●')):
                for terminal in (0, 1):
                    body = ''
                    for i in range(36):
                        indent = (630, 626, 513)[i % 3]
                        gap = 17 * (i // 3) - 85
                        label = '春夏秋冬'*3 + middle
                        if key in ('black', 'blank'):
                            label += '夏秋冬春'*3 + '●●' + '春夏秋冬'*3 + '春夏秋'
                        else:
                            label += '春夏秋冬'*7
                        text = label + '。' + ('' if terminal else '春夏秋冬'*3)
                        props = (f'<w:ind w:left="{indent}" w:right="{gap}"/><w:jc w:val="both"/>'
                                 '<w:adjustRightInd w:val="0"/><w:snapToGrid w:val="0"/>'
                                 '<w:spacing w:line="280" w:lineRule="exact" w:after="0"/>'
                                 f'<w:rPr>{fmt}</w:rPr>')
                        body += para(run(text, fmt), props)
                    yield f'{family}-m{mode}-{key}-end{terminal}', package(body, page, settings=settings)


def print_mixed_symbol_cases():
    yield from _mixed_print_symbols(False)


def print_mixed_opentype_cases():
    yield from _mixed_print_symbols(True)


def _floating_vertical_values(dual):
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for y in ('page', 'margin', 'text'):
            specs = ('inline', 'top', 'center', 'bottom', 'inside', 'outside')
            values = specs if dual else (-4, -8, -12, -16, -20, 0, *specs)
            for i, offset in enumerate(values):
                ypos = f'w:tblpY="{offset}"' if isinstance(offset, int) else f'w:tblpYSpec="{offset}"'
                if dual:
                    ypos = 'w:tblpY="1440" ' + ypos
                table = ('<w:tbl><w:tblPr>'
                         f'<w:tblpPr w:vertAnchor="{y}" w:horzAnchor="margin" w:tblpX="3840" {ypos}/>'
                         '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                         '<w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                         '<w:tr><w:trPr><w:trHeight w:val="360" w:hRule="exact"/></w:trPr>'
                         '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                         + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                body = lines(2, 'Above', line) + table + lines(2, 'Below', line)
                yield f'm{mode}-{y}-i{i}', package(body, settings=settings)


def floating_vertical_values_cases():
    yield from _floating_vertical_values(False)


def floating_dual_vertical_cases():
    yield from _floating_vertical_values(True)


def floating_facing_edge_cases():
    line = '<w:spacing w:line="360" w:lineRule="exact"/>'
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for top, bottom in ((1440, 1440), (720, 2160), (2880, 720)):
            page = section('', margins=f'<w:pgMar w:left="1440" w:top="{top}" w:right="1440" w:bottom="{bottom}"/>')
            for height in (360, 720, 1200):
                for offset in ('inside', 'outside'):
                    table = ('<w:tbl><w:tblPr>'
                             f'<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpX="3840" w:tblpYSpec="{offset}"/>'
                             '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                             '<w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                             f'<w:tr><w:trPr><w:trHeight w:val="{height}" w:hRule="exact"/></w:trPr>'
                             '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                             + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
                    body = lines(2, 'Above', line) + table + lines(2, 'Below', line)
                    body += para('Next', '<w:pageBreakBefore/>' + line) + body
                    yield f'm{mode}-t{top}-h{height}-{offset}', package(body, page, settings=settings)


def _balanced_numeric_lines(continued):
    page = section('<w:docGrid w:linePitch="354"/>',
                   size='<w:pgSz w:w="11906" w:h="30420"/>',
                   margins='<w:pgMar w:top="851" w:right="1701" w:bottom="851" w:left="1701" '
                           'w:header="851" w:footer="992" w:gutter="0"/>')
    for mode in (11, 14, 15):
        settings = ('<w:characterSpacingControl w:val="compressPunctuation"/><w:compat>'
                    '<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for key, font in (('hg', 'HG丸ｺﾞｼｯｸM-PRO'), ('ms', 'ＭＳ 明朝')):
            fmt = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" '
                   f'w:eastAsia="{font}"/><w:sz w:val="20"/>'
                   '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for marks in range(4):
                for kind in ('one', 'two', 'none'):
                    body = ''
                    for index in range(41):
                        inner = ('山、' * marks).ljust(8, '山')
                        first = {'one': '春1夏　春夏2秋冬3花', 'two': '春12夏　春3夏秋冬花',
                                 'none': '春1夏秋春夏2秋冬3花'}[kind]
                        label = first + inner + '森川山海' * 6 + '。'
                        right = index * 8 - 160
                        props = ('<w:jc w:val="both"/><w:adjustRightInd w:val="0"/>'
                                 '<w:autoSpaceDE/><w:autoSpaceDN/>'
                                 f'<w:ind w:right="{right}"/><w:snapToGrid w:val="0"/>'
                                 '<w:spacing w:line="260" w:lineRule="exact" w:after="0"/>'
                                 f'<w:rPr>{fmt}</w:rPr>')
                        if continued:
                            label += '春夏秋冬' * 3
                        body += para(run(label, fmt), props)
                    prefix = 's' if continued else ''
                    yield f'{prefix}{key}-m{mode}-p{marks}-{kind}', package(body, page, settings=settings)


def print_balanced_numeric_stop_cases():
    yield from _balanced_numeric_lines(False)


def print_balanced_numeric_wrap_cases():
    yield from _balanced_numeric_lines(True)


def _floating_text_stack(settings, left, anchor, pad, count, step, delta, text):
    line = '<w:spacing w:line="300" w:lineRule="exact"/>'
    page = section('', margins=f'<w:pgMar w:left="{left}" w:top="1440" w:right="1440" w:bottom="1440"/>')
    body = ''
    for i in range(count):
        offset = 3090 + i * step
        y = 901 + i * delta
        table = ('<w:tbl><w:tblPr>' + f'<w:tblpPr{anchor} w:vertAnchor="text" '
                 f'w:tblpX="{offset}" w:tblpY="{y}"/>'
                 '<w:tblW w:w="3120" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                 f'<w:tblCellMar><w:left w:w="{pad}" w:type="dxa"/></w:tblCellMar>'
                 '</w:tblPr><w:tblGrid><w:gridCol w:w="3120"/></w:tblGrid>'
                 '<w:tr><w:trPr><w:trHeight w:val="360"/></w:trPr>'
                 '<w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/></w:tcPr>'
                 + para('Cell', line) + '</w:tc></w:tr></w:tbl>')
        body += table + para(text, '<w:spacing w:line="393" w:lineRule="exact"/>')
    return package(body, page, settings=settings)


def floating_stacked_text_cases():
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for step in (-100, -1, 0, 1, 100):
            for left in (737, 1440):
                for delta in (0, 50):
                    yield f'm{mode}-x{step}-{left}-d{delta}', _floating_text_stack(
                        settings, left, ' w:horzAnchor="margin"', 0, 12, step, delta, 'Body')


def floating_text_distance_cases():
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for x in ('default', 'text', 'margin'):
            anchor = '' if x == 'default' else f' w:horzAnchor="{x}"'
            for pad in (0, 45):
                yield f'm{mode}-{x}-737-pad{pad}', _floating_text_stack(
                    settings, 737, anchor, pad, 22, 1, 50, '')


def _negative_tab_cases(kinds):
    for mode in (14, 15):
        for pitch in (720, 840, 960):
            settings = (f'<w:defaultTabStop w:val="{pitch}"/><w:compat>'
                        '<w:compatSetting w:name="compatibilityMode" '
                        f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            fmt = ('<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                   '<w:sz w:val="20"/><w:lang w:val="en-US"/>')
            tab = '<w:r><w:tab/></w:r>'
            page = section('', size='<w:pgSz w:w="12300" w:h="29000"/>',
                           margins='<w:pgMar w:top="720" w:right="510" w:bottom="720" w:left="2400"/>')
            for key, prefix in (('empty', ''), ('letter', run('X', fmt)), ('break', run('Y', fmt) + '<w:r><w:br/></w:r>')):
                for kind, count in kinds:
                    hang = ' w:hanging="10"' if kind == 'hanging' else ''
                    body = ''
                    for left in (-2*pitch-1, -2*pitch, -2*pitch+1, -pitch-55, -pitch-6, -pitch-1,
                                 -pitch, -pitch+1, -pitch+10, -260, -156, -127, -121, -120, -119,
                                 -62, -16, -8, -6, -5, -4, -3, -2, -1, 0, 1, 30, 50):
                        props = (f'<w:ind w:left="{left}"{hang}/><w:adjustRightInd w:val="0"/>'
                                 '<w:spacing w:line="270" w:lineRule="exact" w:after="90"/>'
                                 f'<w:rPr>{fmt}</w:rPr>')
                        body += para(prefix + tab * count + run('Mark', fmt), props)
                    yield f'm{mode}-p{pitch}-{key}-{kind}', package(body, page, settings=settings)


def negative_indent_tab_cases():
    yield from _negative_tab_cases((('plain', 1), ('hanging', 1)))


def successive_negative_indent_tab_cases():
    yield from _negative_tab_cases(((2, 2), (3, 3)))


def print_center_tab_trailing_space_cases():
    page = section('', size='<w:pgSz w:w="11906" w:h="29860"/>')
    for mode in (14,15):
        settings = ('<w:defaultTabStop w:val="840"/><w:compat>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for face, tag in (('Cambria','cam'), ('Arial','ar')):
            fmt = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}"/>'
                   '<w:kern w:val="2"/><w:sz w:val="20"/><w:lang w:val="en-US"/>')
            for stop in ('center','right'):
                for n in (0,1,2,4,8,12):
                    body = ''
                    for i in range(25):
                        mark = 6029 + i
                        props = (f'<w:tabs><w:tab w:val="{stop}" w:pos="{mark}"/></w:tabs>'
                                 '<w:spacing w:line="300" w:lineRule="exact" w:after="0"/>'
                                 f'<w:rPr>{fmt}</w:rPr>')
                        content = run('Text', fmt) + '<w:r><w:tab/></w:r>' + run('Midwinter notes for June' + ' '*n, fmt)
                        body += para(content, props)
                    yield f'{tag}-m{mode}-{stop}-s{n}', package(body, page, settings=settings)


def print_number_label_spacing_cases():
    page = section('', size='<w:pgSz w:w="11906" w:h="29660"/>',
                   margins='<w:pgMar w:top="720" w:right="1707" w:bottom="720" w:left="1701"/>')
    for mode in (14, 15):
        opts = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for key, face in (('ce', 'Century'), ('ar', 'Arial'), ('tn', 'Times New Roman')):
            for size in (20, 24):
                fmt = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="ＭＳ 明朝"/>'
                       f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
                for suff in ('tab', 'space', 'nothing'):
                    nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                            '<w:start w:val="1"/><w:numFmt w:val="decimal"/>'
                            f'<w:suff w:val="{suff}"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/>'
                            '<w:pPr><w:ind w:left="960" w:hanging="960"/></w:pPr>'
                            f'<w:rPr>{fmt}</w:rPr></w:lvl></w:abstractNum>'
                            '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
                    num = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
                    body = ''.join(para(run('Test', fmt), num +
                                        f'<w:ind w:left="960" w:hanging="960"/><w:rPr>{fmt}</w:rPr>')
                                   for _ in range(25))
                    yield f'm{mode}-{key}-s{size}-{suff}', package(body, page, numbering=nums, settings=opts)


def print_leader_weight_cases():
    page = section('', size='<w:pgSz w:w="11906" w:h="29600"/>',
                   margins='<w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701"/>')
    for mode in (14, 15):
        opts = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for name,face in (('yu', '游明朝'), ('ms', 'ＭＳ 明朝'), ('ce', 'Century'), ('tn', 'Times New Roman')):
            for bold in (0, 1):
                for italic in (0, 1):
                    body = ''
                    for size in (14, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 28, 30, 32, 35, 36, 40):
                        fmt = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                               f'<w:b w:val="{bold}"/><w:i w:val="{italic}"/>'
                               f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                        props = ('<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="8494"/></w:tabs>'
                                 '<w:spacing w:line="510" w:lineRule="exact" w:after="35"/>'
                                 f'<w:rPr>{fmt}</w:rPr>')
                        body += para(run('AB', fmt) + f'<w:r><w:rPr>{fmt}</w:rPr><w:tab/></w:r>'
                                     + run('1', fmt), props)
                    yield f'm{mode}-{name}-b{bold}-i{italic}', package(body, page, settings=opts)


def print_symbol_row_height_cases():
    page = section('', size='<w:pgSz w:w="11906" w:h="26936"/>')
    for label, face in (('symbol', 'Segoe UI Symbol'), ('ui', 'Segoe UI'), ('black', 'Arial Black')):
        for mode in (14, 15):
            settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                        f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            for scope in ('text', 'table'):
                for line in (240, 259, 276):
                    body = ''
                    for size in (12, 16, 17, 18, 19, 20, 21, 22, 24, 26, 28, 36):
                        def fmt(name):
                            return (f'<w:rFonts w:ascii="{name}" w:hAnsi="{name}" w:eastAsia="{name}"/>'
                                    f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
                        ordinary = fmt('Arial')
                        style = fmt(face)
                        for word in ('•', 'Ab'):
                            props = (f'<w:spacing w:after="0" w:line="{line}" w:lineRule="auto"/>'
                                     f'<w:rPr>{ordinary}</w:rPr>')
                            sample = para(run(word, style) + run(' ', ordinary), props)
                            label_row = para(run('Row', ordinary), props)
                            if scope == 'text':
                                body += sample + label_row
                            else:
                                def cell(text):
                                    return ('<w:tc><w:tcPr><w:tcW w:w="2520" w:type="dxa"/></w:tcPr>'
                                            + text + '</w:tc>')
                                body += ('<w:tbl><w:tblPr><w:tblW w:w="5040" w:type="dxa"/>'
                                         '<w:tblLayout w:type="fixed"/></w:tblPr>'
                                         '<w:tblGrid><w:gridCol w:w="2520"/><w:gridCol w:w="2520"/></w:tblGrid>'
                                         '<w:tr>' + cell(sample) + cell(label_row) + '</w:tr></w:tbl>')
                    yield f'{label}-m{mode}-{scope}-l{line}', package(body, page, settings=settings)


def print_latin_device_kern_cases():
    page = section('', size='<w:pgSz w:w="18000" w:h="24000"/>')
    for face, label in (('Arial', 'ar'), ('Times New Roman', 'tn'), ('Calibri', 'cal'),
                        ('Cambria', 'cam'), ('Century', 'ce')):
        for kern in (0, 1):
            for mode, opentype, fe in ((15, 1, 0), (15, 0, 0), (15, 1, 1), (14, 1, 0), (14, 0, 1)):
                options = '<w:useFELayout/>' if fe else ''
                start = '<w:compatSetting w:uri="http://schemas.microsoft.com/office/word" '
                settings = (f'<w:compat>{options}{start}w:name="compatibilityMode" w:val="{mode}"/>'
                            f'{start}w:name="enableOpenTypeFeatures" w:val="{opentype}"/></w:compat>')
                body = ''
                for size in (16, 18, 19, 20, 21, 22, 23, 24, 26, 28, 30):
                    fmt = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}"/><w:kern w:val="{2 if kern else 0}"/>'
                           f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
                    for phrase in ('summer film Monday common atom map film meter', 'afford coffee offer letter to a staff member',
                                   'ABCDE ZXYK abcdefghijk lmnopq rstuvwxyz', 'Very WAVY Toffee AV Yards To Take AWAY'):
                        body += para(run(phrase, fmt), f'<w:spacing w:line="420" w:lineRule="exact"/><w:rPr>{fmt}</w:rPr>')
                yield f'{label}-k{kern}-m{mode}-o{opentype}-f{fe}', package(body, page, settings=settings)


def print_kerning_source_cases():
    page = section('', size='<w:pgSz w:w="18000" w:h="24000"/>')
    for face,label in (('Arial','ar'),('Calibri','cal')):
        for i in range(16):
            start = '<w:compatSetting w:uri="http://schemas.microsoft.com/office/word" '
            br = '<w:doNotExpandShiftReturn/>'
            settings = (f'<w:compat>{br}</w:compat><w:compat>' if i&1 else f'<w:compat>{br}')
            settings += (f'{start}w:name="compatibilityMode" w:val="15"/>'
                         f'{start}w:name="enableOpenTypeFeatures" w:val="1"/></w:compat>')
            kern = '<w:kern w:val="2"/>'
            props = '<w:pStyle w:val="Book"/>'
            if i&2: props += '<w:jc w:val="both"/>'
            if i&4: props += '<w:ind w:left="720"/>'
            props += '<w:spacing w:line="420" w:lineRule="exact"/>'
            style = ('<w:style w:type="paragraph" w:styleId="Book"><w:name w:val="Book"/>'
                     f'<w:rPr>{kern if i&8 else ""}</w:rPr></w:style>')
            body = ''
            for size in (16, 18, 19, 20, 21, 22, 23, 24, 26, 28, 30):
                fmt = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}"/>{"" if i&8 else kern}'
                       f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
                for phrase in ('summer film Monday common atom map film meter', 'afford coffee offer letter to a staff member',
                               'ABCDE ZXYK abcdefghijk lmnopq rstuvwxyz', 'Very WAVY Toffee AV Yards To Take AWAY'):
                    body += para(run(phrase, fmt), props + f'<w:rPr>{fmt}</w:rPr>')
            yield f'{label}-s{i}', package(body, page, settings=settings, styles=style)


def print_latin_alternate_device_cases():
    page = section('', size='<w:pgSz w:w="18000" w:h="24000"/>')
    for target, label in (('Arial', 'ar'), ('Calibri', 'cal'), ('Times New Roman', 'tn'), ('Cambria', 'cam')):
        kern = 1
        for code in ('same', 'missing'):
            for mode, opentype, fe in ((15, 1, 0), (15, 0, 0), (15, 1, 1)):
                # Word remembers its first fallback for each family as long
                # as the application is open. Give each probe a unique name.
                face = target if code == 'same' else f'Absent {label} {opentype} {fe}'
                alias = face
                options = '<w:useFELayout/>' if fe else ''
                start = '<w:compatSetting w:uri="http://schemas.microsoft.com/office/word" '
                settings = (f'<w:compat>{options}{start}w:name="compatibilityMode" w:val="{mode}"/>'
                            f'{start}w:name="enableOpenTypeFeatures" w:val="{opentype}"/></w:compat>')
                body = ''
                for size in (16, 18, 19, 20, 21, 22, 23, 24, 26, 28, 30):
                    fmt = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}"/><w:kern w:val="{2 if kern else 0}"/>'
                           f'<w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
                    for phrase in ('summer film Monday common atom map film meter', 'afford coffee offer letter to a staff member',
                                   'ABCDE ZXYK abcdefghijk lmnopq rstuvwxyz', 'Very WAVY Toffee AV Yards To Take AWAY'):
                        body += para(run(phrase, fmt), f'<w:spacing w:line="420" w:lineRule="exact"/><w:rPr>{fmt}</w:rPr>')
                parts = package(body, page, settings=settings)
                override = f'<Override PartName="/word/fontTable.xml" ContentType="{CONTENT}fontTable+xml"/>'
                rel = f'<Relationship Id="rIdTable" Type="{REL}fontTable" Target="fontTable.xml"/>'
                parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>', override + '</Types>')
                key = 'word/_rels/document.xml.rels'
                parts[key] = parts[key].replace('</Relationships>', rel + '</Relationships>')
                alt = f'<w:altName w:val="{target}"/>' if alias != target else ''
                parts['word/fontTable.xml'] = (
                    f'<w:fonts xmlns:w="{W}"><w:font w:name="{alias}">{alt}'
                    '<w:charset w:val="01"/><w:family w:val="auto"/>'
                    '<w:pitch w:val="default"/></w:font></w:fonts>')
                yield f'{label}-{code}-o{opentype}-f{fe}', parts


def print_mixed_edge_spaces_cases():
    page = section('', size='<w:pgSz w:w="11904" w:h="30838"/>',
                   margins='<w:pgMar w:top="720" w:right="500" w:bottom="720" w:left="496"/>')
    for mode in (14, 15):
        settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for key, family, asian in (('uni', 'Arial Unicode MS', 'Arial Unicode MS'),
                                   ('ar', 'Arial', 'ＭＳ 明朝'), ('cal', 'Calibri', 'ＭＳ 明朝')):
            fmt = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}" w:eastAsia="{asian}"/>'
                   '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for front in (0, 1):
                for tail in (0, 1):
                    for count in (1, 2):
                        body = ''
                        for i in range(28):
                            label = ' ' * front + ('森林公園 ' * count) + ('木陰散歩' * 11)[:48 - 4 * count]
                            text = label + ' ' * tail + '竹林小道' * 3
                            indent = (221, 236, 255, 264)[i % 4]
                            width = 48 * 210 + round((front + count) * (51 if key == 'cal' else 58)) + i * 6
                            props = (f'<w:ind w:left="{indent}" w:right="{10908-indent-width}"/><w:jc w:val="both"/>'
                                     '<w:adjustRightInd w:val="0"/><w:snapToGrid w:val="0"/>'
                                     '<w:spacing w:line="280" w:lineRule="exact" w:after="0"/>'
                                     f'<w:rPr>{fmt}</w:rPr>')
                            body += para(run(text, fmt), props)
                        yield f'{key}-m{mode}-f{front}-t{tail}-n{count}', package(body, page, settings=settings)


def print_anchor_before_cases():
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for top in (0, 104, 288):
        for before in (0, 3, 48, 144):
            for label in ('empty', 'small', 'full', 'big'):
                body = ''
                for i in range(2):
                    shape = shape_graphic('shape').replace('cy="609600"', 'cy="1391920"')
                    pos = (f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
                           '<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" '
                           'relativeHeight="10" behindDoc="1" locked="0" layoutInCell="1" allowOverlap="1">'
                           '<wp:simplePos x="0" y="0"/>'
                           '<wp:positionH relativeFrom="column"><wp:posOffset>127000</wp:posOffset></wp:positionH>'
                           f'<wp:positionV relativeFrom="paragraph"><wp:posOffset>{top * 635}</wp:posOffset></wp:positionV>'
                           '<wp:extent cx="1219200" cy="1391920"/><wp:wrapTopAndBottom/>'
                           f'<wp:docPr id="{i+1}" name="Mark"/><wp:cNvGraphicFramePr/>'
                           f'{shape}</wp:anchor></w:drawing></w:r>')
                    size = {'empty': 6, 'small': 6, 'full': 24, 'big': 34}[label]
                    font = (f'<w:rFonts w:ascii="ＭＳ Ｐゴシック" w:eastAsia="ＭＳ Ｐゴシック"/>'
                            f'<w:sz w:val="{size}"/>')
                    pos = pos.replace('<w:r>', f'<w:r><w:rPr>{font}</w:rPr>')
                    if label != 'empty':
                        pos += run('Here', font)
                    body += para('Above', '<w:spacing w:line="300" w:lineRule="exact"/>')
                    body += para(pos, f'<w:spacing w:before="{before}"/><w:rPr>{font}</w:rPr>')
                    body += para('Below', '<w:spacing w:line="321" w:lineRule="exact"/>')
                yield f'{label}-t{top}-b{before}', package(body, settings=settings)


def drawing_beside_offset_table_cases():
    for x in range(5090, 5110):
        for name, parts in _drawing_after_table(320, x):
            if name in ('never-0-96-200', 'never-0-250-510', 'overlap-1-96-200'):
                yield f'x{x}-{name}', parts


def windows_printer_text_buffer_cases():
    page = section('', size='<w:pgSz w:w="11655" w:h="30400"/>',
                   margins='<w:pgMar w:top="540" w:right="600" w:bottom="600" w:left="600"/>')
    props = '<w:jc w:val="left"/><w:spacing w:line="333" w:lineRule="exact" w:after="0"/>'
    for face, font in enumerate(('', 'Times New Roman', 'Cambria', 'Arial', 'Calibri', 'ＭＳ 明朝', 'Yu Mincho')):
        for kerning in ('', '<w:kern w:val="2"/>'):
            fmt = ((f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="ＭＳ 明朝"/>'
                   '<w:sz w:val="24"/>') if font else '') + kerning
            for fe in (0, 1):
                settings = ('<w:compat>' + ('<w:useFELayout/>' if fe else '')
                    + '<w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                for long in (0,1):
                    body = ''
                    for word in ('alphabetagammadelta', 'alpha theta omega ', 'a b c d ', '春夏秋冬', 'aa aa a bbbaaaaba '):
                        value = (word * 200)[:(638 if long else 295)]
                        body += para(run(value.rstrip(), fmt), props)
                    yield f'f{face}-k{int(bool(kerning))}-e{fe}-d{long}', package(body,page,settings=settings)


def print_english_breakpoint_cases():
    page = section('', size='<w:pgSz w:w="12360" w:h="31120"/>',
                   margins='<w:pgMar w:top="600" w:right="600" w:bottom="600" w:left="600"/>')
    style = ('<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
             '<w:sz w:val="20"/><w:lang w:val="en-US"/>')
    for mode in (14, 15):
        settings = ('<w:autoHyphenation/><w:hyphenationZone w:val="0"/><w:compat>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        prefix = 'alphabeticprefixtext '
        for k, group in enumerate((
            ('accessibility', 'adipiscing', 'aliqua', 'aliquam', 'aliquip', 'apple'),
            ('application', 'architecture', 'attention', 'automatic', 'beautiful', 'campus'),
            ('characteristics', 'cillum', 'commodo', 'communication', 'complicated', 'computation'),
            ('conditions', 'consectetur', 'consequat', 'consideration', 'culpa', 'cupidatat'),
            ('database', 'demonstration', 'deserunt', 'development', 'difference', 'division'),
            ('documents', 'dolor', 'dolore', 'edition', 'education', 'eiusmod'),
            ('elephant', 'example', 'excellent', 'excepteur', 'exercitation', 'financial'),
            ('fugiat', 'generally', 'history', 'hyphenating', 'incididunt', 'information'),
            ('interactive', 'international', 'ipsum', 'irure', 'labore', 'laboris'),
            ('laborum', 'language', 'local', 'lorem', 'magna', 'maintenance'),
            ('mechanical', 'meetings', 'minim', 'minimum', 'mollit', 'nostrud'),
            ('nulla', 'occaecat', 'office', 'officia', 'operating', 'opportunity'),
            ('organization', 'paragraph', 'pariatur', 'policy', 'processing', 'proident'),
            ('protected', 'quantity', 'reprehenderit', 'section', 'services', 'software'),
            ('structure', 'tempor', 'tempus', 'typography', 'ullamco', 'ullamcorper'),
            ('velit', 'veniam', 'viverra', 'voluptate', 'water', 'windows'),
        )):
            body = ''
            for word in group:
                for keep in range(1, len(word) - 1):
                    width = 120 * (len(prefix) + keep + 1) + 36
                    props = (f'<w:ind w:right="{11160 - width}"/><w:jc w:val="left"/>'
                             '<w:spacing w:line="222" w:lineRule="exact" w:after="0"/>')
                    body += para(run(prefix + word + ' q.', style), props)
            yield f'm{mode}-g{k}-left-p0', package(body, page, settings=settings)


def _shared_horizontal_rules(modes, sizes, insets, columns_per_row):
    page = section('', size='<w:pgSz w:w="11906" w:h="29600"/>',
                   margins='<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>')
    style = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
             '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    for mode in modes:
        opts = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for size in sizes:
            def border(edge, kind):
                return f'<w:{edge} w:val="{kind}" w:sz="{size}" w:space="0" w:color="000000"/>'
            grid = ''.join(border(k, 'single') for k in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'))
            for padding, side in insets:
                margins = ''.join(f'<w:{s} w:w="{padding if side is None or s == side else 0}" w:type="dxa"/>'
                                  for s in ('top', 'left', 'bottom', 'right'))
                for count in columns_per_row:
                    width = 8400 // count
                    columns = f'<w:gridCol w:w="{width}"/>' * count
                    for unit, spacing in (('auto', ''), ('exact', '<w:spacing w:line="320" w:lineRule="exact"/>')):
                        body = ''
                        for bottom in ('single', 'double', 'thick'):
                            for top in ('single', 'double', 'thick'):
                                rows = ''
                                for i in range(3):
                                    cells = ''
                                    for j in range(count):
                                        lines = (border('top', top if i == 1 and not j else 'single')
                                                 + border('bottom', bottom if i == 0 and not j else 'single'))
                                        p = para(run('春の花', style), spacing + f'<w:rPr>{style}</w:rPr>')
                                        cells += (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>'
                                                  f'<w:tcBorders>{lines}</w:tcBorders></w:tcPr>{p}</w:tc>')
                                    rows += f'<w:tr>{cells}</w:tr>'
                                body += ('<w:tbl><w:tblPr><w:tblW w:w="8400" w:type="dxa"/>'
                                         f'<w:tblBorders>{grid}</w:tblBorders><w:tblLayout w:type="fixed"/>'
                                         f'<w:tblCellMar>{margins}</w:tblCellMar></w:tblPr>'
                                         f'<w:tblGrid>{columns}</w:tblGrid>{rows}</w:tbl>' + para('End'))
                        target = side or f'c{count}'
                        yield f'm{mode}-s{size}-p{padding}-{target}-{unit}', package(body, page, settings=opts)


def shared_horizontal_rule_cases():
    yield from _shared_horizontal_rules((14, 15), (2, 4, 8, 12), ((0, None), (16, None)), (1, 2))


def asymmetric_horizontal_rule_cases():
    insets = [(padding, side) for padding in (4, 16, 60) for side in ('top', 'bottom')]
    yield from _shared_horizontal_rules((15,), (4, 8), insets, (1,))


def print_record_boundary_cases():
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
                '<w:compatSetting w:name="enableOpenTypeFeatures" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="1"/></w:compat>')
    line = '<w:spacing w:line="340" w:lineRule="exact" w:after="0"/>'
    # Compare a space with identical adjacent formatting, a separately
    # edited space, and a continuous run with the same text.
    for label, family in (('default', None), ('arial', 'Arial'), ('times', 'Times New Roman')):
        fmt = (f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}"/><w:sz w:val="22"/>'
               if family else '')
        for split in ('one', 'split', 'edited'):
            gap = run(' ', fmt)
            if split == 'edited':
                gap = gap.replace('<w:r>', '<w:r w:rsidRPr="002B516E">')
            body = ''
            for text in ('Sea wall', 'Roof tile', 'Road map', 'Lamp post'):
                row = run(' '.join([text] * 6), fmt) if split == 'one' else gap.join([run(text, fmt)] * 6)
                body += para(row, line)
            yield f'space-{label}-{split}', package(body, settings=settings)

    # Printer pairs on an installed proportional face. The disabled
    # setting keeps the same letters as an unkerned control.
    for kern in (0, 2):
        for size in (18, 20, 24):
            fmt = ('<w:rFonts w:ascii="Cambria" w:hAnsi="Cambria"/>'
                   f'<w:kern w:val="{kern}"/><w:sz w:val="{size}"/><w:lang w:val="en-US"/>')
            body = ''
            for align in ('left', 'center', 'right', 'both'):
                body += para(run('AVALON Yard To Work Wave Travel AT View', fmt),
                             line + f'<w:jc w:val="{align}"/><w:rPr>{fmt}</w:rPr>')
            yield f'pair-k{kern}-s{size}', package(body, settings=settings)


def space_revision_cases():
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
                '<w:compatSetting w:name="enableOpenTypeFeatures" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="1"/></w:compat>')
    fmt = '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="22"/>'
    prop = '<w:spacing w:line="340" w:lineRule="exact" w:after="0"/>'
    edit = ' w:rsidRPr="002B516E"'
    other = ' w:rsidRPr="002713A9"'
    insert = ' w:rsidR="004900F1"'
    def tagged(s, attr):
        return run(s, fmt).replace('<w:r>', f'<w:r{attr}>')
    controls = (
        ('none', '', '', '', ''),
        ('edit', '', edit, '', ''),
        ('insert', '', insert, '', ''),
        ('equal', edit, edit, edit, ''),
        ('new-edit', edit, other, edit, ''),
        ('new-run', insert, '', insert, ''),
        ('left', edit, edit, '', ''),
        ('right', '', edit, edit, ''),
        ('default', '', insert, '', insert),
        ('both', insert, insert + edit, insert, insert),
        ('unset', '', '', insert, insert),
    )
    for name, left, middle, right, default in controls:
        body = ''
        for a, b, c in (('Road', ' ', 'map '), ('Room', 'in', 'ess '),
                        ('Modern', ' text', ' plan '), ('Steel', '0', 'work ')):
            part = ''.join(tagged(a, left) + tagged(b, middle) + tagged(c, right)
                           for _ in range(4))
            row = para(part, prop)
            if default:
                attrs = default.replace('w:rsidR', 'w:rsidRDefault')
                row = row.replace('<w:p>', f'<w:p{attrs}>')
            body += row
        yield name, package(body, settings=settings)


def print_cell_decimal_cases():
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
                '<w:compatSetting w:name="enableOpenTypeFeatures" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="1"/></w:compat>')
    line = '<w:spacing w:line="340" w:lineRule="exact" w:after="0"/>'
    # A decimal field containing both Western digits and Japanese text
    # abuts the right edge of a fixed cell.
    for width in (2000, 2040, 2080, 2120):
        fmt = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="MS Mincho"/>'
               '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        content = (run('45例', fmt) + '<w:r><w:tab/></w:r>' + run('5.625項目', fmt))
        tabs = '<w:tabs><w:tab w:val="decimal" w:pos="1460"/></w:tabs>'
        cell = para(content, tabs + line + f'<w:rPr>{fmt}</w:rPr>')
        table = (f'<w:tbl><w:tblPr><w:tblW w:w="{width}" w:type="dxa"/>'
                 '<w:tblLayout w:type="fixed"/></w:tblPr>'
                 f'<w:tblGrid><w:gridCol w:w="{width}"/></w:tblGrid><w:tr><w:tc>'
                 f'<w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                 + cell + '</w:tc></w:tr></w:tbl>')
        yield f'cell-w{width}', package(table + para(''), settings=settings)


def print_tab_reflow_cases():
    # Move the cell edge across the first ideograph after a decimal tab.
    # Text preceding the stop must not introduce digit spacing after it.
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
                '<w:compatSetting w:name="enableOpenTypeFeatures" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="1"/></w:compat>')
    fmt = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="MS Mincho"/>'
           '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    line = '<w:spacing w:line="340" w:lineRule="exact" w:after="0"/>'
    tabs = '<w:tabs><w:tab w:val="decimal" w:pos="1460"/></w:tabs>'
    page = section(size='<w:pgSz w:w="12240" w:h="31500"/>')
    for label, before in [('combined', '45例'), ('digits', '45'), ('dotted', '45.1'), ('text', '例')]:
        text = run(before, fmt) + '<w:r><w:tab/></w:r>' + run('5.625項目', fmt)
        cell = para(text, tabs + line + f'<w:rPr>{fmt}</w:rPr>')
        body = ''
        for width in range(2320, 2440, 5):
            body += (f'<w:tbl><w:tblPr><w:tblW w:w="{width}" w:type="dxa"/>'
                     '<w:tblLayout w:type="fixed"/></w:tblPr>'
                     f'<w:tblGrid><w:gridCol w:w="{width}"/></w:tblGrid><w:tr><w:tc>'
                     f'<w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>'
                     + cell + '</w:tc></w:tr></w:tbl>' + para('', line))
        yield label, package(body, final_section=page, settings=settings)


def print_anchor_record_cases():
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic
    # A floating object takes no width. Its position in the source still
    # determines the origin of the next printed character, even within a run.
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    drawing = (f'<w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
               '<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" '
               'relativeHeight="10" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">'
               '<wp:simplePos x="0" y="0"/>'
               '<wp:positionH relativeFrom="column"><wp:posOffset>3810000</wp:posOffset></wp:positionH>'
               '<wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV>'
               '<wp:extent cx="1219200" cy="609600"/><wp:wrapNone/>'
               '<wp:docPr id="1" name="Mark"/><wp:cNvGraphicFramePr/>'
               f'{shape_graphic("shape")}</wp:anchor></w:drawing>')
    for key, font, before, after in (('latin', 'Calibri', 'ivory', 'Tail'),
                                     ('kana', 'ＭＳ 明朝', '漢字かな', '文字列')):
        fmt = (f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="{font}"/>'
               '<w:sz w:val="22"/>')
        first = f'<w:t>{before}</w:t>'
        last = f'<w:t>{after}</w:t>'
        for split, contents in (
            ('single', (first + drawing + last,)),
            ('leading', (first, drawing + last)),
            ('trailing', (first + drawing, last)),
            ('separate', (first, drawing, last)),
            ('plain', (first + last,)),
            ('plain-split', (first, last)),
        ):
            runs = ''.join(f'<w:r><w:rPr>{fmt}</w:rPr>{part}</w:r>' for part in contents)
            yield f'{key}-{split}', package(para(runs))


def print_hyphen_space_cases():
    # Narrow the measure around the first hyphenation point. The last
    # printed character occupies space even though it has no source run.
    page = section('', size='<w:pgSz w:w="12240" w:h="31680"/>',
                   margins='<w:pgMar w:top="360" w:right="1440" w:bottom="360" w:left="1440"/>')
    settings = ('<w:autoHyphenation/><w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    style = ('<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>'
             '<w:sz w:val="21"/><w:lang w:val="en-US"/>')
    for word, count in (('difference', 13), ('deserunt', 19), ('ullamco', 11)):
        body = ''
        # Arial advances for a and space in 2048 font units at 10.5 pt.
        nominal = round((count * 1139 + (count - 1) * 1.5 * 569) * 210 / 2048)
        for diff in range(-24, 40):
            width = nominal + diff
            props = (f'<w:ind w:right="{9360-width}"/><w:jc w:val="both"/>'
                     '<w:spacing w:line="210" w:lineRule="exact" w:after="0"/>')
            body += para(run('a ' * count + word + ' q.', style), props)
        yield f'{word}-c{count}', package(body, page, settings=settings)


def print_centered_record_cases():
    # The border of the rounding interval is visible in the position
    # of the closing mark, 10 or 30 device dots into the compression.
    page = section('', size='<w:pgSz w:w="11906" w:h="30520"/>',
                   margins='<w:pgMar w:top="720" w:right="1701" w:bottom="720" w:left="1701"/>')
    for mode in (12, 14, 15):
        settings = ('<w:characterSpacingControl w:val="compressPunctuation"/><w:compat>'
                    '<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for size in (20, 21, 24):
            fmt = ('<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/>'
                   f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
            for name, sample in (('first', '森・川と花と空（青）空、'),
                                 ('middle', '海、空、光・花、山'),
                                 ('last', '風、空、木、山、海・波'),
                                 ('repeat', '天・地・海：山；森'),
                                 ('adjacent', '春、・空・「花」'),
                                 ('pair', '花（海：森）波、陸・谷、')):
                text = sample.ljust(35, '山')
                body = ''
                for shift in (0, 6, 12, 18, 24, 30, 36, 48, 60, 72, 84, 96, 108):
                    for delta in (-1, 0, 1):
                        right = 8504 - size * 350 + shift + delta
                        props = ('<w:jc w:val="left"/><w:adjustRightInd w:val="0"/>'
                                 f'<w:ind w:right="{right}"/><w:snapToGrid w:val="0"/>'
                                 '<w:spacing w:line="311" w:lineRule="exact" w:after="0"/>'
                                 f'<w:rPr>{fmt}</w:rPr>')
                        body += para(run(text, fmt), props)
                yield f'v{mode}-s{size}-{name}', package(body, page, settings=settings)


def print_wave_dash_cases():
    # Some faces map U+301C and U+FF5E to the same glyph. Vary their
    # first occurrence across runs, sizes, pages and physical typefaces.
    settings = ('<w:compat><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, face in (('mincho', '游明朝'), ('gothic', '游ゴシック'), ('ms', 'ＭＳ 明朝')):
        for label, first, second in (('wave', '〜', '～'), ('tilde', '～', '〜')):
            for change in ('run', 'size', 'page', 'face'):
                body = ''
                for row, letter in enumerate((first, second, first + second)):
                    font = '游ゴシック' if change == 'face' and row == 1 else face
                    size = 30 if change == 'size' and row == 1 else 21
                    fmt = (f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="{font}"/>'
                           f'<w:sz w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                    br = '<w:pageBreakBefore/>' if change == 'page' and row == 1 else ''
                    props = br + '<w:spacing w:line="600" w:lineRule="exact" w:after="0"/>'
                    body += para(run('山' + letter + '海', fmt), props)
                yield f'{key}-{label}-{change}', package(body, settings=settings)


def print_join_footer_cases():
    # The final paragraph mark can be joined to a paragraph whose mark
    # was deleted. Footer indexes restart at zero, outside the body join.
    mark = '<w:rPr><w:del w:id="1" w:author="A"/></w:rPr>'
    removed = '<w:del w:id="2" w:author="A"><w:r><w:delText>Cut</w:delText></w:r></w:del>'
    refs = reference('footer', 'footer1')
    for label, footer in (('page', para(field('PAGE'), '<w:jc w:val="center"/>')),
                          ('plain', para('Footer')),
                          ('many', lines(4, 'Footer'))):
        for tail, content in (
                ('empty', para(removed, mark) + '<w:p/>'),
                ('joined', para('Left', mark) + para('Right')),
                ('normal', para('Left') + para('Right')),
                ('after', para(removed, mark) + '<w:p/>' + para('Next')),
                ('hidden', para('Left', '<w:rPr><w:vanish/></w:rPr>') + para('Right')),
                ('break', para('<w:r><w:br w:type="page"/></w:r>') + para('Left', mark) + para('Right'))):
            body = para('Body') + content
            yield f'{tail}-{label}', package(body, section(references=refs),
                                              stories={'footer1': ('footer', footer)})


def tab_near_margin_cases():
    for mode in (12, 14, 15):
        for kind in ('implicit', 'hanging', 'custom', 'both'):
            for count in (1, 3, 5):
                settings = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                            f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                face = 'ＭＳ 明朝'
                fmt = (f'<w:rFonts w:ascii="{face}" w:hAnsi="{face}" w:eastAsia="{face}"/>'
                       '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                body = ''
                for offset in range(-4, 13):
                    pos = count * 210 + offset
                    props = ''
                    if kind != 'implicit':
                        tabs = f'<w:tab w:val="left" w:pos="{pos}"/>' if kind in ('custom', 'both') else ''
                        props += f'<w:tabs>{tabs}<w:tab w:val="left" w:pos="1800"/></w:tabs>'
                    props += '<w:spacing w:line="420" w:lineRule="exact" w:after="0"/>'
                    if kind != 'custom':
                        props += f'<w:ind w:left="{pos}" w:hanging="{pos}"/>'
                    content = run('夏' * count, fmt) + f'<w:r><w:rPr>{fmt}</w:rPr><w:tab/></w:r>' + run('冬空', fmt)
                    body += para(content, props)
                yield f'm{mode}-{kind}-{count}', package(body, settings=settings)


def hanging_inherited_cases():
    """Mix character and twip indents inherited through two styles."""
    page = section('', size='<w:pgSz w:w="11906" w:h="16838"/><w:docGrid w:type="lines" w:linePitch="360"/>',
                   margins='<w:pgMar w:top="1440" w:right="1701" w:bottom="1620" w:left="1701"/>')
    fmt = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
           '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    parent = 'w:leftChars="344" w:left="902" w:hangingChars="100" w:hanging="180"'
    base = ('<w:style w:type="paragraph" w:styleId="Base"><w:name w:val="Base"/>'
            f'<w:pPr><w:ind {parent}/></w:pPr><w:rPr>{fmt}</w:rPr></w:style>')
    body = ''
    for attr in (
        'w:left="441" w:hanging="216"',
        'w:left="674" w:hanging="672"',
        'w:left="674" w:hanging="0"',
        'w:left="674" w:hangingChars="0" w:hanging="672"',
        'w:left="674" w:firstLine="200"',
        'w:hanging="252"',
        'w:firstLine="252"',
        'w:left="674" w:hangingChars="0"',
        'w:left="674" w:leftChars="0" w:hanging="0"',
        'w:left="674" w:leftChars="0" w:hanging="672"',
        'w:left="674" w:leftChars="0"',
        'w:start="674" w:startChars="0" w:hangingChars="80"',
        'w:leftChars="200" w:firstLineChars="50"',
    ):
        props = ('<w:pStyle w:val="Note"/><w:spacing w:line="360" w:lineRule="exact"/>'
                 f'<w:ind {attr}/><w:rPr>{fmt}</w:rPr>')
        body += para(run('春夏', fmt) + '<w:r><w:br/></w:r>' + run('秋冬', fmt), props)

    for mode in (12, 14, 15):
        settings = ('<w:defaultTabStop w:val="840"/><w:compat><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        for source, name in (('first', 'firstLineChars'), ('hang', 'hangingChars'), ('none', 'firstLine')):
            for value in (0, 100, 180):
                indent = f'w:leftChars="0" w:left="1797" w:hanging="356" w:{name}="{value}"'
                styles = base + ('<w:style w:type="paragraph" w:styleId="Note"><w:name w:val="Note"/>'
                                 f'<w:basedOn w:val="Base"/><w:pPr><w:ind {indent}/></w:pPr>'
                                 f'<w:rPr>{fmt}</w:rPr></w:style>')
                yield f'm{mode}-{source}-{value}', package(body, page, settings=settings, styles=styles)


def table_title_story_cases():
    """A table can carry the first section over several page boundaries."""
    settings = '<w:evenAndOddHeaders/><w:defaultTabStop w:val="720"/>'
    stories = {}

    def references(which):
        refs = ''
        for role in ('header', 'footer'):
            for variant, suffix in (('first', 'First'), ('even', 'Even'), ('default', 'Odd')):
                key = f'{role}{which}{variant}'
                label = which + role[0].upper() + suffix
                stories[key] = (role, para(run(label)))
                refs += f'<w:{role}Reference w:type="{variant}" r:id="{key}"/>'
        return refs

    margins = ('<w:pgMar w:top="900" w:right="900" w:bottom="900" w:left="900" '
               'w:header="290" w:footer="320"/>')
    size = '<w:pgSz w:w="7200" w:h="7200"/>'
    first = section_break(size=size, margins=margins, references=references('A'))
    following = references('B')
    for count in (4, 12, 18, 25):
        table = ('<w:tbl><w:tblPr><w:tblW w:w="4500" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                 '<w:tblGrid><w:gridCol w:w="4500"/></w:tblGrid>')
        for i in range(count):
            table += ('<w:tr><w:trPr><w:cantSplit/><w:trHeight w:val="600" w:hRule="exact"/></w:trPr>'
                      '<w:tc><w:tcPr><w:tcW w:w="4500" w:type="dxa"/></w:tcPr>' +
                      para(run(f'Row {i + 1}')) + '</w:tc></w:tr>')
        body = (table + '</w:tbl>' + first + para(run('New section')) +
                para(run('End'), '<w:pageBreakBefore/>'))
        for restart in (0, 2):
            num = '<w:pgNumType w:start="2"/>' if restart else ''
            for title in (0, 1):
                sect = section(num + f'<w:titlePg w:val="{title}"/>', size=size,
                               margins=margins, references=following)
                yield (f'rows-{count}-title-{title}-restart-{restart}',
                       package(body, sect, settings=settings, stories=stories))


def square_print_cases():
    # Probe the printer's 240 twip paper-size tolerance on each axis.
    body = ''
    for i in range(16):
        props = ('<w:spacing w:line="380" w:lineRule="exact" w:before="0" w:after="0"/>'
                 f'<w:ind w:left="{i * 333}"/>')
        body += para(run(f'AB{i}'), props)
    for dw, dh in (
        (0, 0), (120, 0), (239, 0), (240, 0), (241, 0), (242, 0), (244, 0),
        (360, 0), (-240, 0), (0, -240), (0, -239), (0, 239), (0, 240),
        (0, 241), (0, 242), (150, 150), (240, -240), (0, 310), (-360, 0),
        (600, 0), (960, 960),
    ):
        w, h = 7200 + dw, 7200 + dh
        page = section('', size=f'<w:pgSz w:w="{w}" w:h="{h}"/>',
                       margins='<w:pgMar w:left="480" w:right="480" w:top="360" w:bottom="360"/>')
        yield f'{w}-{h}', package(body, page)


def bookmark_target_cases():
    """Resolve a forward and a backward PAGEREF across the same manual break."""
    br = '<w:br w:type="page"/>'
    field = ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
             '<w:r><w:instrText xml:space="preserve"> PAGEREF B1 \\h </w:instrText></w:r>'
             '<w:r><w:fldChar w:fldCharType="separate"/></w:r>' + run('0') +
             '<w:r><w:fldChar w:fldCharType="end"/></w:r>')
    settings = ('<w:defaultTabStop w:val="720"/><w:compat><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    page = section('<w:pgNumType w:fmt="decimal" w:start="5"/>',
                   size='<w:pgSz w:w="7200" w:h="7920"/>',
                   margins='<w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>')
    line = '<w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'
    start = f'<w:r>{br}</w:r>'
    for where, prefix in (
        ('start', start),
        ('middle', f'<w:r><w:t>A</w:t>{br}</w:r>'),
        ('split', run('A') + start),
        ('own', ''),
        ('double', start * 2),
        ('inner', start + run('A') + start),
        ('before', ''),
        ('last', start),
    ):
        text = ('<w:r><w:lastRenderedPageBreak/><w:t>Target</w:t></w:r>'
                if where == 'last' else run('Target'))
        target = '<w:bookmarkStart w:id="1" w:name="B1"/>' + text + '<w:bookmarkEnd w:id="1"/>'
        for gap in (0, 180, 460):
            head = line.replace('before="0"', f'before="{gap}"', 1)
            if where == 'before':
                head = '<w:pageBreakBefore/>' + head
            # The last two row counts put the start of the next paragraph
            # close to the bottom margin, before applying its space above.
            for rows in (5, 17, 18):
                body = para(run('To ') + field + run(' end'), line)
                body += ''.join(para(run(f'Line {n}'), line) for n in range(rows))
                if where == 'own':
                    body += para(start, line)
                body += para(prefix + target, head)
                body += para(run('Back ') + field + run(' end'), line)
                yield f'{where}-{gap}-{rows}', package(body, page, settings=settings)


def web_margin_cases():
    """Check nested div margins and resolve the web settings relationship."""

    def websettings(margin, child, right=0):
        def div(key, left, children=''):
            return (
                f'<w:div w:id="{key}"><w:marLeft w:val="{left}"/><w:marRight w:val="{right}"/>'
                f'<w:marTop w:val="0"/><w:marBottom w:val="0"/>{children}</w:div>'
            )

        nested = '<w:divsChild>' + div(2, child) + '</w:divsChild>'
        return f'<w:webSettings xmlns:w="{W}"><w:divs>{div(1, margin, nested)}{div(3, 0)}</w:divs></w:webSettings>'

    def webexample(margin, child, mode, suffix='', right=0):
        pr = '<w:spacing w:line="420" w:lineRule="atLeast"/>'
        indent = {
            'plain': '',
            'left': '<w:ind w:left="240"/>',
            'hang': '<w:ind w:hanging="240"/>',
            'first': '<w:ind w:firstLine="240"/>',
            'right': '',
            'tab': '',
            'table': '',
        }[mode]
        align = '<w:jc w:val="right"/>' if mode == 'right' else ''
        fmt = (
            '<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hint="eastAsia"/>'
            '<w:sz w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>'
        )
        body = ''
        for key in (1, 2, 3, None):
            div_id = f'<w:divId w:val="{key}"/>' if key else ''
            text = (
                ('春夏秋冬山川海空田畑' * 4 + '星南北東西') if mode != 'table' else '春夏秋冬山川'
            )
            content = (
                run(text, fmt)
                if mode != 'tab'
                else run('春', fmt) + '<w:r><w:tab/></w:r>' + run('秋冬', fmt)
            )
            body += para(content, pr + indent + align + div_id + '<w:rPr>' + fmt + '</w:rPr>')
        if mode == 'table':
            body = (
                '<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                '<w:tblGrid><w:gridCol w:w="7200"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="7200" '
                'w:type="dxa"/></w:tcPr>' + body + '</w:tc></w:tr></w:tbl><w:p/>'
            )
        p = package(body)
        name = 'webSettings' + suffix
        p['[Content_Types].xml'] = p['[Content_Types].xml'].replace(
            '</Types>',
            f'<Override PartName="/word/{name}.xml" ContentType="{CONTENT}webSettings+xml"/></Types>',
        )
        p['word/_rels/document.xml.rels'] = p['word/_rels/document.xml.rels'].replace(
            '</Relationships>',
            f'<Relationship Id="rIdWeb" Type="{REL}webSettings" Target="{name}.xml"/></Relationships>',
        )
        p[f'word/{name}.xml'] = websettings(margin, child, right)
        return p

    for a, b, mode in [
        (240, 480, 'plain'),
        (240, 480, 'left'),
        (0, 960, 'hang'),
        (480, 0, 'hang'),
        (360, 240, 'first'),
        (0, 480, 'tab'),
        (240, 240, 'right'),
        (0, 480, 'table'),
        (0, 0, 'plain'),
    ]:
        yield f'{mode}-{a}-{b}', webexample(a, b, mode)
    for mode in ('plain', 'right'):
        yield f'{mode}-right', webexample(0, 0, mode, right=960)
    yield 'linked', webexample(480, 480, 'plain', 'Test')


def aligned_edge_cases():
    """Exercise exact-fit, centered and right-aligned CJK lines."""

    for key, f in [('ms', 'ＭＳ 明朝'), ('gothic', 'ＭＳ ゴシック')]:
        for sz in (19, 20, 21, 22):
            fmt = (
                f'<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:hint="eastAsia"/>'
                f'<w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>'
            )
            page = section(
                size='<w:pgSz w:w="15000" w:h="31000"/>',
                margins='<w:pgMar w:top="720" w:bottom="720" w:left="1440" w:right="1440"/>',
            )
            for n in [20, 40]:
                body = ''
                for delta in (-2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 11, 20):
                    for align in ('left', 'center', 'right'):
                        for more in (0, 5):
                            text = ('春夏秋冬山川海空田畑' * 5)[: n + more]
                            pr = (
                                '<w:widowControl w:val="0"/><w:spacing w:line="300" w:lineRule="exact"/>'
                                f'<w:ind w:right="{12120 - n * sz * 10 - delta}"/><w:jc w:val="{align}"/><w:rPr>{fmt}</w:rPr>'
                            )
                            body += para(run(text, fmt), pr)
                yield f'{key}-{sz}-{n}', package(body, page)


def sheet_orientation_cases():
    """Vary the logical page, physical sheet and even-page margins independently."""

    for mode, settings in [
        ('two', '<w:printTwoOnOne/>'),
        ('off', '<w:printTwoOnOne w:val="0"/>'),
        ('mirror', '<w:mirrorMargins/>'),
        ('both', '<w:mirrorMargins/><w:printTwoOnOne/>'),
        ('book', '<w:bookFoldPrinting/>'),
    ]:
        for kind, w, h in [('tall', 11907, 16839), ('wide', 15840, 12240)]:
            for orientation in ('landscape', 'portrait'):
                size = f'<w:pgSz w:w="{w}" w:h="{h}" w:orient="{orientation}"/>'
                margins = '<w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="720" w:header="720" w:footer="720" w:gutter="0"/>'
                line = '<w:spacing w:line="400" w:lineRule="exact"/>'
                body = ''
                for pg in range(4):
                    new_page = '<w:pageBreakBefore/>' if pg else ''
                    body += para(f'Left {pg + 1}', new_page + line)
                    body += para('Center', line + '<w:jc w:val="center"/>')
                    body += para('Right', line + '<w:jc w:val="right"/>')
                yield (
                    f'{mode}-{kind}-{orientation}',
                    package(body, section(size=size, margins=margins), settings=settings),
                )


def hidden_row_cases():
    """Keep visible rows and following paragraphs aligned when a table row is hidden."""

    def doc(site, hidden, grid=0, kind='auto', count=1):
        page = section('<w:docGrid w:type="lines" w:linePitch="360"/>' if grid else '')
        settings = '<w:defaultTabStop w:val="720"/><w:compat><w:useFELayout/><w:adjustLineHeightInTable/><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>'

        def row(text='', hide=False, table_header=False):
            mark = '<w:hideMark/>' if hide else ''
            height = (
                ('<w:trHeight w:val="120" w:hRule="' + kind + '"/>')
                if not text and kind != 'auto'
                else ''
            )
            cell = para(text) if text else '<w:p/>'
            if table_header:
                height += '<w:tblHeader/>'
            return f'<w:tr><w:trPr>{height}</w:trPr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/>{mark}</w:tcPr>{cell}</w:tc></w:tr>'

        lead = {
            'start': '',
            'prior': para('Before'),
            'empty': '<w:p/>',
            'inner': '',
            'end': '',
            'break': '<w:p><w:r><w:br w:type="page"/></w:r></w:p>',
            'header': '',
        }[site]
        tbl = (
            '<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
            '<w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid>'
        )
        tbl += row('Upper') if site in ('end', 'inner') else ''
        tbl += row('', hidden, site == 'header') * count
        if site != 'end':
            tbl += row('Lower')
        return package(lead + tbl + '</w:tbl>' + para('After'), page, settings=settings)

    for g in (0, 1):
        for site in ('start', 'prior', 'empty', 'inner', 'end', 'break', 'header'):
            for hide in (0, 1):
                yield f'{site}-{g}-{hide}', doc(site, hide, g)
    for site in ('start', 'prior', 'inner'):
        yield f'double-{site}', doc(site, True, count=2)
        for mode in ('atLeast', 'exact'):
            yield f'{mode}-{site}', doc(site, True, kind=mode)


def blank_table_marker_cases():
    """Check leading text, the table end marker and the grid pitch together."""

    def doc(
        h=24,
        lead='\xa0',
        mid='\xa0\xa0',
        hide=True,
        grid=True,
        row=True,
        tab=True,
        face='ＭＳ Ｐゴシック',
        c=True,
    ):
        def pr(a, e, s):
            return (
                f'<w:rFonts w:ascii="{a}" w:hAnsi="{a}" w:eastAsia="{e}" w:cs="{a}"/>'
                f'<w:kern w:val="0"/><w:sz w:val="{s}"/><w:szCs w:val="{s}"/>'
            )

        t = 'Times New Roman'

        def p(text='', size=20, leadfont=None, east=face, align='left', extra=''):
            r = pr(leadfont or t, east, size)
            return (
                '<w:p>'
                + f'<w:pPr><w:widowControl/><w:jc w:val="{align}"/><w:rPr>{r}</w:rPr></w:pPr>'
                + (run(text, r + extra) if text else '')
                + '</w:p>'
            )

        def r1():
            return [p('', h, face), p('', 20, t, t), p('', 20, t, t)]

        def r2():
            return [
                p('ABCDEF'),
                p(mid),
                p('Text', align='right', extra='<w:b/><w:u w:val="single"/>'),
            ]

        def tr(items, first=False):
            result = '<w:tr><w:trPr><w:jc w:val="center"/></w:trPr>'
            for i, cell in enumerate(items):
                width = [2550, 100, 2350][i] if first else 0
                kind = 'pct' if first else 'auto'
                valign = 'center' if first and i != 1 else 'bottom'
                result += (
                    f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="{kind}"/><w:vAlign w:val="{valign}"/>'
                    + ('<w:hideMark/>' if hide else '')
                    + '</w:tcPr>'
                    + cell
                    + '</w:tc>'
                )
            return result + '</w:tr>'

        body = p(lead, h, face) if lead is not None else ''
        if tab:
            body += (
                '<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:jc w:val="center"/>'
                '<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>'
                '<w:tblGrid><w:gridCol w:w="4337"/><w:gridCol w:w="170"/><w:gridCol w:w="3997"/></w:tblGrid>'
                + (tr(r1(), True) if row else '')
                + tr(r2(), not row)
                + '</w:tbl>'
            )
        else:
            body += p('ABCDEF')
        body += p('Text') + p('Test')
        sect = section(
            '<w:docGrid w:type="lines" w:linePitch="360"/>' if grid else '',
            size='<w:pgSz w:w="11906" w:h="16838"/>',
            margins='<w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" w:header="851" w:footer="992" w:gutter="0"/>',
        )
        settings = (
            '<w:defaultTabStop w:val="840"/><w:characterSpacingControl w:val="compressPunctuation"/>'
            '<w:compat><w:spaceForUL/><w:balanceSingleByteDoubleByteWidth/><w:doNotLeaveBackslashAlone/><w:ulTrailSpace/>'
            '<w:doNotExpandShiftReturn/>'
            + ('<w:adjustLineHeightInTable/>' if c else '')
            + '<w:useFELayout/>'
            '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
            '<w:compatSetting w:name="enableOpenTypeFeatures" w:uri="http://schemas.microsoft.com/office/word" w:val="1"/></w:compat>'
        )
        rs = package(body, sect, settings=settings)
        st = rs['word/styles.xml']
        rs['word/styles.xml'] = (
            st[: st.index('<w:rFonts')]
            + pr(t, face, 21)
            + '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>'
            + st[st.index('</w:rPr>') :]
        )
        return rs

    for t in (0, 1):
        for g in (0, 1):
            for name, txt in [
                ('space', ' '),
                ('none', None),
                ('empty', ''),
                ('nbsp', '\xa0'),
                ('ascii', 'Z'),
                ('kanji', '山'),
            ]:
                yield f'a{t}-g{g}-{name}', doc(lead=txt, grid=g, tab=t)
    for setting in ('row', 'c', 'hide'):
        yield setting, doc(**{setting: False})
    for h in (20, 21, 22, 23, 25, 26, 28, 30):
        yield f'h{h}', doc(h=h)
    for name, txt in [('space', ' '), ('empty', ''), ('nbsp', '\xa0'), ('ascii', 'Z')]:
        yield f'mid-{name}', doc(mid=txt)


def japanese_symbol_spacing_cases():
    """Measure Latin text beside iteration marks, square units and Roman numerals."""
    codes = list(map(ord, '々〆〇゛゜ゝゞー・ヽヾㇰ㋐㋾㎡㌢Ⅲⅲ、火'))

    def doc(face, mode, balance, auto, symfont):
        def form(a, e):
            return (
                f'<w:rFonts w:ascii="{a}" w:hAnsi="{a}" w:eastAsia="{e}" w:hint="eastAsia"/><w:sz w:val="20"/><w:szCs w:val="20"/>'
                '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>'
            )

        r = form(face, face)
        r2 = form(symfont, symfont)
        pr = (
            '<w:widowControl w:val="0"/>'
            + f'<w:autoSpaceDE w:val="{auto}"/><w:autoSpaceDN w:val="{auto}"/><w:adjustRightInd w:val="0"/>'
            '<w:snapToGrid w:val="0"/><w:spacing w:line="240" w:lineRule="exact"/><w:jc w:val="left"/>'
            f'<w:rPr>{r}</w:rPr>'
        )
        s = (
            '<w:defaultTabStop w:val="720"/><w:characterSpacingControl w:val="doNotCompress"/>'
            f'<w:compat><w:balanceSingleByteDoubleByteWidth w:val="{balance}"/><w:useFELayout/>'
            f'<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>'
        )
        page = section(
            size='<w:pgSz w:w="11906" w:h="31680"/>',
            margins='<w:pgMar w:left="720" w:top="720" w:bottom="720" w:right="720"/>',
        )
        body = ''
        for ch in map(chr, codes):
            for pair in ['人2', '人A', '2火', 'A火']:
                body += para(run(pair[0] + ch + pair[1], r), pr)
                body += para(run(pair[0], r) + run(ch, r2) + run(pair[1], r), pr)
        return package(body, page, settings=s)

    for key, face, symfont in [
        ('ms', 'ＭＳ 明朝', 'ＭＳ 明朝'),
        ('ui', 'Meiryo UI', 'Meiryo UI'),
        ('go', 'ＭＳ ゴシック', 'ＭＳ ゴシック'),
    ]:
        for mode, b in [(15, 0), (15, 1), (14, 1)]:
            for auto in (0, 1):
                yield f'{key}-{mode}-{b}-{auto}', doc(face, mode, b, auto, symfont)


def hanging_mark_print_cases():
    # The final mark may hang past the right indent even without
    # compression. Keep both the comma and closing-bracket controls.
    fmt = ('<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="ＭＳ ゴシック" w:cs="Calibri"/>'
           '<w:sz w:val="21"/><w:szCs w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    page = section(size='<w:pgSz w:w="11906" w:h="31680"/>',
                   margins='<w:pgMar w:top="720" w:left="1200" w:right="1200" w:bottom="720" '
                           'w:header="360" w:footer="360" w:gutter="0"/>')
    for width in (8820, 8844, 8870, 8925, 8940, 8995):
        props = ('<w:widowControl w:val="0"/><w:adjustRightInd w:val="0"/><w:snapToGrid w:val="0"/>'
                 f'<w:spacing w:line="300" w:lineRule="exact"/><w:ind w:right="{9506 - width}"/>'
                 f'<w:jc w:val="both"/><w:rPr>{fmt}</w:rPr>')
        body = ''.join(
            para(run('春夏秋冬山海空' * 6 + mark + space + tail, fmt), props)
            for mark in ('。', '、', '）', '秋', '．')
            for space in ('', ' ', '  ', '　')
            for tail in ('冬山川', '')
        )
        for mode in (14, 15):
            for spacing in ('compressPunctuation', 'doNotCompress'):
                settings = ('<w:defaultTabStop w:val="720"/>'
                            f'<w:characterSpacingControl w:val="{spacing}"/><w:compat><w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode" '
                            f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
                yield f'{mode}-{spacing[0]}-{width}', package(body, page, settings=settings)


def hanging_space_print_cases():
    # Sweep both sides of the half-cell and full-cell limits. A soft wrap
    # and an identical paragraph end can round differently in Word 2010.
    fmt = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/>'
           '<w:sz w:val="21"/><w:szCs w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    page = section(size='<w:pgSz w:w="14800" w:h="31680"/>',
                   margins='<w:pgMar w:top="720" w:left="1200" w:right="1200" w:bottom="720" '
                           'w:header="360" w:footer="360" w:gutter="0"/>')
    body = ''
    for count in (8, 12, 21, 23, 31, 35, 41, 42, 43, 46):
        for delta in (-1, 0, 1, 42, 105, 106, 147, 189, 209):
            width = 210 * count + delta
            props = ('<w:widowControl w:val="0"/><w:adjustRightInd w:val="0"/><w:snapToGrid w:val="0"/>'
                     f'<w:spacing w:line="320" w:lineRule="exact"/><w:ind w:right="{12400 - width}"/>'
                     f'<w:jc w:val="both"/><w:rPr>{fmt}</w:rPr>')
            for space, tail in (('', '冬川'), ('', ''), (' ', '冬川'), ('  ', ''), ('　', '')):
                body += para(run(('春夏秋冬山海空' * 7)[:count] + '、' + space + tail, fmt), props)
    for mode in (14, 15):
        for spacing in ('compressPunctuation', 'doNotCompress'):
            settings = ('<w:defaultTabStop w:val="720"/>'
                        f'<w:characterSpacingControl w:val="{spacing}"/><w:compat><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode" '
                        f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            yield f'{mode}-{spacing[0]}-21', package(body, page, settings=settings)


def automatic_before_print_cases():
    """Measure the origin before each paragraph and the visible gap separately."""
    def document(font, size, line, margin, before, after, kind=0):
        fmt = (f'<w:rFonts w:ascii="{font}" w:eastAsia="{font}" w:hAnsi="{font}" w:cs="{font}"/>'
               f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>')
        style = ('<w:style w:type="paragraph" w:styleId="Line"><w:name w:val="Line"/>'
                 '<w:basedOn w:val="Normal"/>'
                 f'<w:pPr><w:spacing w:before="{before}" w:after="{after}"/></w:pPr></w:style>')
        settings = ('<w:defaultTabStop w:val="720"/><w:compat><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
        page = section(size='<w:pgSz w:w="11906" w:h="25500"/>',
                       margins=f'<w:pgMar w:top="{margin}" w:right="1080" w:bottom="1080" w:left="1080"/>')
        text = '春夏秋冬' if font == 'ＭＳ 明朝' else 'Jade type'
        body = ''
        for index in range(54):
            # Explicit spacing, the same spacing inherited from Line, and
            # a sweep across the preceding paragraph's trailing gap.
            gap = (before + index * 7) % 83 if kind == 2 else before
            ref = '<w:pStyle w:val="Line"/>' if kind == 1 else ''
            spaces = '' if ref else f' w:before="{gap}" w:after="{after}"'
            pr = (f'{ref}<w:spacing{spaces} w:line="{line}" w:lineRule="auto"/>'
                  f'<w:rPr>{fmt}</w:rPr>')
            body += para(run(text, fmt), pr)
        return package(body, page, settings=settings, styles=style)

    gaps = ((0, 0, 0), (44, 0, 0), (44, 0, 1), (0, 44, 0), (44, 44, 0),
            (34, 51, 0), (61, 23, 0), (44, 0, 2), (44, 32, 2))
    for family, font, size, line in (
        ('ms', 'ＭＳ 明朝', 20, 280),
        ('ca', 'Cambria', 20, 259),
        ('cal', 'Cambria', 22, 240),
    ):
        for index, gap in enumerate(gaps):
            for margin in (720, 723):
                yield f'{family}-{index}-{margin}', document(font, size, line, margin, *gap)
    for line in (240, 250, 259, 276, 280, 288, 300, 312, 360, 480):
        yield f'sweep-{line}', document('ＭＳ 明朝', 20, line, 720, 44, 0, 2)


def print_vertical_anchor_cases():
    """Check absolute baselines and the interaction between Western and East Asian runs."""
    def document(font, east, size, line, align, text, rule):
        fmt = (f'<w:rFonts w:ascii="{font}" w:eastAsia="{east}" w:hAnsi="{font}" w:cs="{font}"/>'
               f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>')
        settings = ('<w:defaultTabStop w:val="720"/><w:compat><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
        page = section(size='<w:pgSz w:w="11906" w:h="30500"/>',
                       margins='<w:pgMar w:top="720" w:right="1080" w:bottom="1080" w:left="1080"/>')
        pr = (f'<w:spacing w:before="0" w:after="0" w:line="{line}" w:lineRule="{rule}"/>'
              f'<w:textAlignment w:val="{align}"/><w:rPr>{fmt}</w:rPr>')
        return package(para(run(text, fmt), pr) * 48, page, settings=settings)

    for family, font, east, text in (
        ('ms', 'ＭＳ 明朝', 'ＭＳ 明朝', '四季'),
        ('yu', 'Times New Roman', '游明朝', '四季'),
        ('ca', 'Cambria', 'Cambria', 'Jade'),
        ('tn', 'Times New Roman', 'Times New Roman', 'Jade'),
        ('ym', 'Times New Roman', '游明朝', '春Jade夏'),
    ):
        for size, line, rule in ((24, 240, 'auto'), (21, 240, 'auto'),
                                 (24, 280, 'auto'), (24, 480, 'exact')):
            for align in ('baseline', 'top', 'center', 'bottom'):
                name = f'{family}-{size}-{line}-{align}'
                yield name, document(font, east, size, line, align, text, rule)


def print_moved_tab_cases():
    """Recompute a default tab after a word moves between numbered lines."""
    def fmt(size, bold=False):
        return ('<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria" w:cs="Cambria"/>'
                + ('<w:b/>' if bold else '') + f'<w:kern w:val="2"/><w:sz w:val="{size}"/>'
                f'<w:szCs w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')

    def document(kind, width, split):
        settings = ('<w:defaultTabStop w:val="840"/><w:compat><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
        page = section(size=f'<w:pgSz w:w="{width + 1440}" w:h="29400"/>',
                       margins='<w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>')
        indent = (333, 680, 240)[kind]
        normal, bold, small = fmt(22), fmt(22, True), fmt(18)
        nums = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0">'
                '<w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/>'
                f'<w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{indent}"/></w:pPr>'
                f'<w:rPr>{normal}</w:rPr></w:lvl></w:abstractNum>'
                '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
        pr = ('<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
              '<w:spacing w:before="0" w:after="0" w:line="264" w:lineRule="auto"/>'
              f'<w:ind w:firstLine="{0 if kind == 1 else 680}"/><w:jc w:val="left"/>'
              f'<w:rPr>{normal}</w:rPr>')

        def tabbed(text, props):
            if split:
                return f'<w:r><w:rPr>{props}</w:rPr><w:tab/></w:r>' + run(text, props)
            return run(text, props).replace('<w:t ', '<w:tab/><w:t ')

        def row(i):
            # Vary the distance to the next stop in two-glyph steps, including
            # the case where a closing parenthesis is the first glyph to overflow.
            if kind == 0:
                return (run('California by riverside', normal) + run(' ' + '.' * 139 + ' ', small)
                        + run('5 ', normal) + run('Blue ', bold) + run('(Wildflower) ', normal)
                        + run('Northern region ', bold) + run(' ' + '.' * (91 + 2 * i) + ' ', small)
                        + run('3 Valley ', bold) + run('(Evergreen)', normal) + run(' Jade', bold)
                        + tabbed('Blueberries', bold) + run(' ' + '.' * 88, small) + run('32', bold))
            if kind == 1:
                return (run('Valley Mountain', normal) + run(' ' + '.' * (149 + 2 * i) + ' ', small)
                        + run('4 2.3 ', normal) + tabbed('Sunflowers by silver rivers', normal)
                        + run('.' * 61 + ' ', small) + run('7', normal))
            return (run('Elm ' * (2 + i) + '(Green) Park', normal) + tabbed('Flowers in May', normal)
                    + run(' ' + '.' * 31, small) + run('32', normal))

        return package(''.join(para(row(i), pr) for i in range(25)), page,
                       settings=settings, numbering=nums)

    for kind in range(3):
        for width in (8650, 9140, 9630, 9720, 9767, 9870):
            for split in (0, 1):
                yield f'k{kind}-{width}-{split}', document(kind, width, split)


def print_terminal_bracket_cases():
    """Vary the shortage at a closing bracket from one twip to half a cell."""
    settings = ('<w:characterSpacingControl w:val="compressPunctuation"/><w:compat>'
                '<w:balanceSingleByteDoubleByteWidth/><w:lineWrapLikeWord6/>'
                '<w:usePrinterMetrics/><w:useWord97LineBreakRules/><w:doNotUseEastAsianBreakRules/>'
                '<w:useFELayout/><w:useAltKinsokuLineBreakRules/>'
                '<w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="11"/></w:compat>')
    prefix = '春夏秋冬、海原、野山、青空、「雪山」森の川'
    text = prefix + '風' * (42 - len(prefix)) + '」山桜春空'
    for size in (*range(14, 29), 30, 32, 33, 36, 40):
        page = section(size=f'<w:pgSz w:w="{size * 430 + 3402}" w:h="24000"/>',
                       margins='<w:pgMar w:top="1418" w:right="1701" w:bottom="1134" w:left="1701"/>')
        fmt = ('<w:rFonts w:ascii="Times New Roman" w:eastAsia="ＭＳ 明朝" w:hAnsi="Times New Roman" '
               'w:cs="Times New Roman" w:hint="eastAsia"/>'
               f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for side in ('both', 'left'):
            body = ''
            for gap in (1, 5, 9, 14, 18, 21, 24, 29, 36, 41, 48, 53, 57, 66, 69, 74, 81, 89, 93, 99):
                cut = max(1, round(gap * size / 20))
                pr = ('<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                      f'<w:ind w:right="{cut}"/><w:jc w:val="{side}"/><w:textAlignment w:val="baseline"/>'
                      f'<w:rPr>{fmt}</w:rPr>')
                body += para(run(text, fmt), pr)
            yield f'ms-{size}-{side}', package(body, page, settings=settings)


def print_kinsoku_ending_cases():
    """Test the last two possible break positions with and without earlier punctuation."""
    fmt = ('<w:rFonts w:ascii="Times New Roman" w:eastAsia="ＭＳ 明朝" w:hAnsi="Times New Roman" '
           'w:cs="Times New Roman" w:hint="eastAsia"/><w:sz w:val="20"/><w:szCs w:val="20"/>'
           '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    flags = ('balanceSingleByteDoubleByteWidth', 'lineWrapLikeWord6', 'usePrinterMetrics',
             'useWord97LineBreakRules', 'doNotUseEastAsianBreakRules', 'useFELayout',
             'useAltKinsokuLineBreakRules')
    common = (('old', 127, 11, True), ('disabled', 127, 11, False), ('base', 0, 11, True),
              ('std', 127, 15, True), ('modern', 127, 15, False), ('simple', 33, 11, True))
    legacy = (('alt', 64, 11, True), ('alt6', 66, 11, True), ('six', 2, 11, True),
              ('off6', 2, 11, False), ('off', 0, 11, False), ('offalt', 64, 11, False),
              ('full', 127, 14, True), ('std', 127, 15, True))
    for group, cases, widths in (
        ('mixed', common, (8543, 8585, 8650, 8690, 8715)),
        ('plain', common, (8410, 8450, 8490, 8510, 8543, 8650, 8690)),
        ('legacy', legacy, (8410, 8500, 8525, 8543, 8599)),
        ('fixed', common, (8410, 8543)),
    ):
        spacing = 'doNotCompress' if group == 'fixed' else 'compressPunctuation'
        lead = '春夏秋冬、海原、野山、青空、「雪山」森の川' if group == 'mixed' else '春夏秋冬海原野山青空雪山森の川'
        for label, mask, mode, overflow in cases:
            enabled = ''.join(f'<w:{flag}/>' for i, flag in enumerate(flags) if mask & (1 << i))
            settings = (f'<w:characterSpacingControl w:val="{spacing}"/><w:compat>{enabled}'
                        '<w:compatSetting w:name="compatibilityMode" '
                        f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            pr = ('<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                  + ('' if overflow else '<w:overflowPunct w:val="0"/>')
                  + f'<w:jc w:val="both"/><w:textAlignment w:val="baseline"/><w:rPr>{fmt}</w:rPr>')
            body = ''
            for mark in '）］｝」』】〕〉》、，。．':
                for count in (43, 44):
                    text = lead + '風' * (count - len(lead) - 1) + mark + '春夏秋冬森山川空海雪'
                    body += para(run(text, fmt), pr)
            for width in widths:
                if group == 'legacy' and label == 'std' and width in (8410, 8543):
                    continue  # Already covered by the plain group.
                page = section(size=f'<w:pgSz w:w="{width + 3402}" w:h="24000"/>',
                               margins='<w:pgMar w:top="1418" w:right="1701" w:bottom="1134" w:left="1701"/>')
                yield f'{group}-{label}-{width}', package(body, page, settings=settings)


def print_cell_punctuation_cases():
    """Use identical punctuation at a paragraph edge in a cell and in body text."""
    page = section(size='<w:pgSz w:w="11906" w:h="17920"/>',
                   margins='<w:pgMar w:top="1418" w:right="1701" w:bottom="1134" w:left="1701"/>')
    flags = ('balanceSingleByteDoubleByteWidth', 'lineWrapLikeWord6', 'usePrinterMetrics',
             'useWord97LineBreakRules', 'doNotUseEastAsianBreakRules', 'useFELayout',
             'useAltKinsokuLineBreakRules')
    widths = (3880, 3900, 3910, 3950, 3980, 3999, 4000, 4001,
              4020, 4050, 4099, 4100, 4101, 4120, 4150, 4158)

    def document(mask, mode, face, mark, cell, overflow='auto'):
        fonts = (f'<w:rFonts w:ascii="Times New Roman" w:eastAsia="{face}" '
                 'w:hAnsi="Times New Roman" w:cs="Times New Roman" w:hint="eastAsia"/>'
                 '<w:sz w:val="20"/><w:szCs w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        enabled = ''.join(f'<w:{flag}/>' for i, flag in enumerate(flags) if mask & (1 << i))
        settings = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                    f'<w:compat>{enabled}<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        text = '春夏秋冬天気山桜の季節風の空の光と雲の山' + mark + '春夏秋冬雪山の桜'
        option = '' if overflow == 'auto' else f'<w:overflowPunct w:val="{overflow}"/>'
        body = ''
        for width in widths:
            right = (4356 - 198 if cell else 8504) - width
            pr = ('<w:spacing w:before="0" w:after="0" w:line="340" w:lineRule="exact"/>'
                  f'{option}<w:ind w:right="{right}"/><w:jc w:val="both"/>'
                  f'<w:textAlignment w:val="baseline"/><w:rPr>{fonts}</w:rPr>')
            body += para(run(text, fonts), pr)
        if cell:
            body = ('<w:tbl><w:tblPr><w:tblW w:w="8707" w:type="dxa"/><w:tblInd w:w="1" w:type="dxa"/>'
                    '<w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="99" w:type="dxa"/>'
                    '<w:right w:w="99" w:type="dxa"/></w:tblCellMar></w:tblPr>'
                    '<w:tblGrid><w:gridCol w:w="4351"/><w:gridCol w:w="4356"/></w:tblGrid>'
                    '<w:tr><w:tc><w:tcPr><w:tcW w:w="4351" w:type="dxa"/></w:tcPr><w:p/></w:tc>'
                    '<w:tc><w:tcPr><w:tcW w:w="4356" w:type="dxa"/></w:tcPr>'
                    + body + '</w:tc></w:tr></w:tbl>' + para(''))
        return package(body, page, settings=settings)

    marks = (('comma', '、'), ('quote', '」'), ('stop', '。'), ('ordinary', '風'))
    for key, face in (('hg', 'HG丸ｺﾞｼｯｸM-PRO'), ('ms', 'ＭＳ 明朝')):
        for label, mask, mode in (('legacy', 127, 11), ('modern', 127, 15), ('std', 32, 15), ('base', 0, 11)):
            for kind in ('table', 'body'):
                for tag, mark in marks:
                    yield f'{key}-{label}-{kind}-{tag}', document(mask, mode, face, mark, kind == 'table')
    for label, mode, mask in (('first', 11, 0), ('legacy', 11, 127), ('wrap6', 11, 2),
                              ('all14', 14, 127), ('all15', 15, 127), ('new', 15, 0), ('minus', 11, 125)):
        for option in ('auto', '0', '1'):
            if option == 'auto' and label in ('first', 'legacy', 'all15'):
                continue  # The MS Mincho cases above already cover these.
            for tag, mark in marks[:2]:
                yield f'{label}-{option}-{tag}', document(mask, mode, 'ＭＳ 明朝', mark, True, option)


def print_gothic_spacing_cases():
    """Keep the alias, a known Gothic face and Mincho on the same spacing grid."""
    page = section(size='<w:pgSz w:w="11906" w:h="16838"/>',
                   margins='<w:pgMar w:top="851" w:right="851" w:bottom="851" w:left="1474"/>')
    pr = ('<w:snapToGrid w:val="0"/><w:spacing w:after="0" w:line="400" w:lineRule="exact"/>'
          '<w:ind w:left="720" w:hanging="766"/><w:jc w:val="left"/>')

    def fonts(east, latin):
        return f'<w:rFonts w:ascii="{latin}" w:eastAsia="{east}" w:hAnsi="{latin}" w:hint="eastAsia"/>'

    def document(east, balanced, kern, size, mid):
        settings = ('<w:characterSpacingControl w:val="compressPunctuation"/><w:compat>'
                    + ('<w:balanceSingleByteDoubleByteWidth/>' if balanced else '')
                    + '<w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                      'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
        props = (f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
                 + ('<w:kern w:val="2"/>' if kern else '')
                 + '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        body = ''
        for track in (3, 0, 1, 2, 4, 5, 6, -1, -2, -3):
            fmt = props + f'<w:spacing w:val="{track}"/>'
            prefix = fonts('ＭＳ ゴシック', 'ＭＳ ゴシック') + fmt
            middle = fonts(east, 'Times New Roman') + fmt
            suffix = fonts('ＭＳ 明朝', 'Times New Roman') + fmt
            for count in (4, 3, 6):
                text = (run('第１２号山森'[:count], prefix) + run(mid, middle)
                        + run('春夏秋冬の海と空に咲く桜の森の景色を歩く道', suffix))
                body += para(text, pr)
        return package(body, page, settings=settings)

    for key, east in (('go', 'ＭＳ ゴシック'), ('mi', 'ＭＳ 明朝'), ('old', 'ｺﾞｼｯｸ'), ('prop', 'ＭＳ Ｐゴシック')):
        for balanced in (0, 1):
            for kern in (0, 1):
                for size in (18, 20, 21):
                    yield f'{key}-{balanced}-{kern}-{size}', document(east, balanced, kern, size, '　')
    for key, east in (('half', 'ｺﾞｼｯｸ'), ('full', 'ゴシック'), ('go', 'ＭＳ ゴシック')):
        for kind, text in (('kanji', '山空海春夏秋冬森'), ('mixed', '空星桜、１２３雪春')):
            for size in (18, 21):
                yield f'{key}-{kind}-{size}', document(east, True, True, size, text)


def print_cell_vertical_cases():
    yield from _cell_vertical_samples(margins=False)


def _cell_vertical_samples(*, margins):
    """Vary line height and top margin at both sides of a 600 dpi rounding boundary."""
    if margins:
        faces = (('cm', 'Cambria', 18, 'Ab'), ('ms', 'ＭＳ 明朝', 20, '春風'), ('cm', 'Cambria', 20, 'Hi'))
        spacing = [(0, top) for top in range(1416, 1421)] + [(21, 1418), (21, 1419)]
        heights, count = (277, 483), 28
        pitches = ((265, 'auto'),)
    else:
        faces = (('cm', 'Cambria', 20, 'Ab'), ('ms', 'ＭＳ 明朝', 20, '春風'), ('ms', 'ＭＳ 明朝', 21, '山桜'))
        spacing = [(0, 1418), (21, 1418)]
        heights, count = (297, 522), 24
        pitches = ((240, 'auto'), (265, 'auto'), (208, 'exact'))
    for key, name, size, text in faces:
        fmt = (f'<w:rFonts w:ascii="{name}" w:eastAsia="{name}" w:hAnsi="{name}" w:cs="{name}"/>'
               f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>')
        for pitch, line_rule in pitches:
            for repeat, height in enumerate(heights, 1):
                for row_rule in ('exact', 'atLeast'):
                    for space, top in spacing:
                        pr = (f'<w:spacing w:before="{space}" w:after="0" w:line="{pitch}" w:lineRule="{line_rule}"/>'
                              f'<w:textAlignment w:val="baseline"/><w:rPr>{fmt}</w:rPr>')
                        label = run(text, fmt)
                        if repeat == 2:
                            label += f'<w:r><w:rPr>{fmt}</w:rPr><w:br/></w:r>' + run(text, fmt)
                        cells = ''
                        for align in ('top', 'center', 'bottom'):
                            cells += ('<w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/>'
                                      f'<w:vAlign w:val="{align}"/></w:tcPr>{para(label, pr)}</w:tc>')
                        rows = ''.join(
                            f'<w:tr><w:trPr><w:trHeight w:val="{height + n}" w:hRule="{row_rule}"/></w:trPr>'
                            f'{cells}</w:tr>' for n in range(count))
                        table = ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                                 '</w:tblPr><w:tblGrid>' + '<w:gridCol w:w="2400"/>' * 3
                                 + '</w:tblGrid>' + rows + '</w:tbl>')
                        page = section(size='<w:pgSz w:w="11906" w:h="21000"/>',
                                       margins=f'<w:pgMar w:top="{top}" w:right="1701" w:bottom="1134" w:left="1701"/>')
                        keyname = f'{key}-{size}-{pitch}-{repeat}-{row_rule.lower()}-{space}'
                        if margins:
                            keyname += f'-{top}'
                        yield keyname, package(table + para(run(text, fmt), pr), page)


def print_cell_inset_cases():
    yield from _cell_vertical_samples(margins=True)


def print_after_table_cases():
    """Check the paragraph following rows whose fractional heights accumulate."""
    fmt = ('<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria" w:cs="Cambria"/>'
           '<w:sz w:val="20"/><w:szCs w:val="20"/><w:lang w:val="en-US"/>')
    pr = ('<w:spacing w:before="0" w:after="0" w:line="265" w:lineRule="auto"/>'
          f'<w:textAlignment w:val="baseline"/><w:rPr>{fmt}</w:rPr>')
    cells = ''.join('<w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/>'
                    f'<w:vAlign w:val="{align}"/></w:tcPr>{para(run("Q", fmt), pr)}</w:tc>'
                    for align in ('top', 'center', 'bottom'))
    borders = ''.join(f'<w:{side} w:val="single" w:sz="{size}"/>'
                      for side, size in (('top', 8), ('bottom', 8), ('insideH', 4)))

    def table(heights, rule, margin):
        rows = ''.join(f'<w:tr><w:trPr><w:trHeight w:val="{ht}" w:hRule="{rule}"/></w:trPr>{cells}</w:tr>'
                       for ht in heights)
        return ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/>'
                f'<w:tblBorders>{borders}</w:tblBorders>'
                f'<w:tblCellMar><w:top w:w="{margin}" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/></w:tblCellMar>'
                '</w:tblPr><w:tblGrid>' + '<w:gridCol w:w="2400"/>' * 3 + '</w:tblGrid>' + rows + '</w:tbl>'
                + para(run('W', fmt), pr))

    for top in (664, 1418):
        page = section(size='<w:pgSz w:w="11906" w:h="16841"/>',
                       margins=f'<w:pgMar w:top="{top}" w:right="510" w:bottom="664" w:left="396"/>')
        for margin in (0, 63, 84):
            for height in (0, 301, 302, 303, 304, 305):
                first = [height] * 10 if height else [303] * 3 + [523, 743, 303, 303, 743, 303, 488]
                second = [height] * 14 if height else [303] * 4 + [523, 303, 743, 303, 488]
                for rule in ('atLeast', 'exact'):
                    body = table(first, rule, margin) + table(second, rule, margin)
                    yield f'{top}-{margin}-{height}-{rule.lower()}', package(body, page)


def print_fixed_scale_cases():
    """Word printer widths for common percent scales in Japanese text."""
    scales = (100, 98, 99, 101, 102, 110, 119, 80, 90, 120, 125, 150, 200, 50, 95, 105)
    sample = '春夏秋冬の雪山桜花の丘星の光と空に浮かぶ雲の青さが遠くの山と海を包む一日花火温泉'

    def document(face, size, alignment, kind):
        fmt = (f'<w:rFonts w:ascii="{face}" w:cs="{face}" w:eastAsia="{face}" w:hAnsi="{face}"/>'
               f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
               '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        settings = ('<w:compat><w:ulTrailSpace/><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
        page = section(size='<w:pgSz w:w="11900" w:h="16840"/>',
                       margins='<w:pgMar w:top="1320" w:bottom="580" w:left="1020" w:right="1000"/>')
        pr = ('<w:spacing w:before="0" w:after="0" w:line="440" w:lineRule="exact"/>'
              f'<w:ind w:left="1332" w:right="588"/><w:jc w:val="{alignment}"/>'
              f'<w:rPr>{fmt}</w:rPr>')

        def row(percent):
            def segment(text, scale=percent, tracking=0):
                return run(text, fmt + f'<w:w w:val="{scale}"/><w:spacing w:val="{tracking}"/>')

            if kind == 'c':
                return segment(sample[:15])
            if kind == 'a':
                return segment('abc123UVDEF670zx')
            if kind == 'm':
                return (segment(sample[:3], 100, -2) + segment('、　', percent, -2)
                        + segment(sample[4:15], 100, -2))
            if kind == 's':
                return ''.join(segment(sample[i:i+3], percent, t)
                               for i, t in zip(range(0, 15, 3), (0, 1, -2, 2, -1)))
            if kind == 'j':
                return segment(sample + '。' + sample[:20])
            return segment(sample[:3]) + segment('1234', 100) + segment(sample[4:15])

        return package(''.join(para(row(p), pr) for p in scales), page, settings=settings)

    for key, name, sizes in (('ms', 'ＭＳ 明朝', (20, 21, 22, 24)),
                             ('mg', 'ＭＳ ゴシック', (19, 20, 23, 26))):
        for size in sizes:
            for kind in 'camdsj':
                sides = ('left', 'center') if key == 'ms' else ('left',)
                for side in (('left', 'both') if kind == 'j' else sides):
                    yield f'{key}-{size}-{kind}-{side}', document(name, size, side, kind)


def print_scaled_boundary_cases():
    """Place Latin and numeric boundaries either side of Word's wrap threshold."""
    sample = '春夏秋冬の雪山桜花の丘星の光と空に浮かぶ雲の青さが遠くの山と海を包む一日花火温泉'

    def document(face, size, cjk_scale, ascii_scale, middle):
        fmt = (f'<w:rFonts w:ascii="{face}" w:cs="{face}" w:eastAsia="{face}" w:hAnsi="{face}"/>'
               f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
               '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        settings = ('<w:compat><w:ulTrailSpace/><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
        page = section(size='<w:pgSz w:w="11900" w:h="16840"/>',
                       margins='<w:pgMar w:top="1320" w:bottom="580" w:left="1020" w:right="1000"/>')

        def segment(text, percent):
            return run(text, fmt + f'<w:w w:val="{percent}"/><w:spacing w:val="0"/>')

        line = (segment(sample[:3], cjk_scale) + segment(middle, ascii_scale)
                + segment(sample[4:15], cjk_scale))
        # Each boundary adds a quarter of the preceding face's scaled em.
        cjk = (128 * cjk_scale // 100) / 128
        latin = (128 * ascii_scale // 100) / 128
        ideal = round(size * 10 * (14.25 * cjk + 2.25 * latin))
        body = ''
        for offset in (-75, -48, -24, -12, -8, -4, -2, -1, 0, 1, 2, 4, 8, 12, 24, 48, 75):
            right = 11900 - 1020 - 1000 - 1332 - ideal - offset
            pr = ('<w:spacing w:before="0" w:after="0" w:line="440" w:lineRule="exact"/>'
                  f'<w:ind w:left="1332" w:right="{right}"/><w:jc w:val="left"/>'
                  f'<w:rPr>{fmt}</w:rPr>')
            body += para(line, pr)
        return package(body, page, settings=settings)

    for key, name, size in (('ms', 'ＭＳ 明朝', 20), ('mg', 'ＭＳ ゴシック', 26)):
        for cjk, latin in ((100, 100), (80, 100), (125, 100), (200, 100), (100, 80),
                           (100, 125), (100, 200), (125, 80), (80, 125), (110, 110)):
            for label, text in (('num', '1234'), ('word', 'Wind')):
                yield f'{key}-{cjk}-{latin}-{label}', document(name, size, cjk, latin, text)


def print_expanded_stop_cases():
    """Exercise justification with a half-dot of slack per gap beside a line-ending stop."""
    text = '春夏秋冬の雪山桜花の丘星の光と空に浮かぶ雲の青さが遠くの山と海を包む一日花火温泉'
    page = section(size='<w:pgSz w:w="12800" w:h="16840"/>',
                   margins='<w:pgMar w:top="920" w:bottom="580" w:left="1020" w:right="1000"/>')
    settings = ('<w:compat><w:ulTrailSpace/><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    for key, name, size in (('mg', 'ＭＳ ゴシック', 19), ('ms', 'ＭＳ 明朝', 20),
                            ('mg', 'ＭＳ ゴシック', 21), ('ms', 'ＭＳ 明朝', 24)):
        fmt = (f'<w:rFonts w:ascii="{name}" w:cs="{name}" w:eastAsia="{name}" w:hAnsi="{name}"/>'
               f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
               '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for scale in (80, 100, 125, 150, 200):
            pitch = size * 10 * ((128 * scale) // 100) / 128
            for mark, stop in (('stop', '。'), ('full', '空')):
                segment = run(text[:20] + stop + text[21:31], fmt + f'<w:w w:val="{scale}"/>')
                body = ''
                for dots in (0.5, 1.5, 3.5, 7.5):
                    for delta in (-1, 0, 1):
                        width = round(21 * pitch + 20 * dots * 2.4) + delta
                        right = 12800 - 1020 - 1000 - 352 - width
                        pr = ('<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                              f'<w:ind w:left="352" w:right="{right}"/><w:jc w:val="both"/>'
                              f'<w:rPr>{fmt}</w:rPr>')
                        body += para(segment, pr)
                yield f'{key}-{size}-{scale}-{mark}', package(body, page, settings=settings)


def print_wrap_vertical_cases():
    """Probe each coordinate around a twip boundary, with and without table cells."""
    for kind in ('body', 'table'):
        for axis in ('y', 'h', 'd'):
            for delta in (0, 20, 190, 300, 317, 318, 404, 571, 633, 635, 660, 968, 1280):
                if delta == 0 and axis != 'y':
                    continue
                offsets = tuple(delta if axis == key else 0 for key in ('y', 'h', 'd'))
                yield f'{kind}-{axis}-{delta}', _vertical_frame(1644, 'page', 'bt', offsets, kind == 'table')


def _vertical_frame(x_twips, reference, wrap, offsets, table=False):
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic

    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    settings = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    props = ('<w:rFonts w:ascii="Cambria" w:eastAsia="Cambria" w:hAnsi="Cambria" w:cs="Cambria"/>'
             '<w:sz w:val="22"/><w:kern w:val="2"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    y_delta, height_delta, distance = offsets
    base = {'page': 874, 'margin': 0, 'neg': -172}[reference]
    origin = 'margin' if reference == 'margin' else 'page'
    y = base * 635 + y_delta
    cx = 10210 * 635 if wrap == 'sq' else 29947
    cy = (1764 if reference == 'page' else 1764 - base) * 635 + height_delta
    shape = shape_graphic('shape').replace('cx="1219200" cy="609600"', f'cx="{cx}" cy="{cy}"')
    wrapping = '<wp:wrapSquare wrapText="bothSides"/>' if wrap == 'sq' else '<wp:wrapTopAndBottom/>'
    anchor = (
        f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
        f'<wp:anchor distT="0" distB="{distance}" distL="114300" distR="114300" simplePos="0" '
        'relativeHeight="10" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">'
        '<wp:simplePos x="0" y="0"/>'
        f'<wp:positionH relativeFrom="page"><wp:posOffset>{x_twips * 635}</wp:posOffset></wp:positionH>'
        f'<wp:positionV relativeFrom="{origin}"><wp:posOffset>{y}</wp:posOffset></wp:positionV>'
        f'<wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>'
        f'{wrapping}<wp:docPr id="1" name="Mark"/><wp:cNvGraphicFramePr/>'
        f'{shape}</wp:anchor></w:drawing></w:r>')
    line = ('<w:spacing w:before="0" w:line="265" w:lineRule="auto" w:after="0"/>'
            f'<w:rPr>{props}</w:rPr>')
    body = para(anchor + run('A', props), line)
    if table:
        rows = ''
        for n in range(12):
            cells = ''
            for align in ('top', 'center', 'bottom'):
                cells += ('<w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/>'
                          f'<w:vAlign w:val="{align}"/></w:tcPr>{para(run(chr(66+n), props), line)}</w:tc>')
            rows += f'<w:tr><w:trPr><w:trHeight w:val="{350+n}" w:hRule="exact"/></w:trPr>{cells}</w:tr>'
        body += ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                 '<w:tblGrid>' + '<w:gridCol w:w="2400"/>' * 3 + '</w:tblGrid>' + rows + '</w:tbl>')
    body += ''.join(para(run(chr(78+n), props), line) for n in range(12))
    page = section('', size='<w:pgSz w:w="11906" w:h="16838"/>',
                   margins=('<w:pgMar w:top="874" w:right="736" w:bottom="736" w:left="1329" '
                            'w:header="350" w:footer="259" w:gutter="0"/>'))
    return package(body, page, settings=settings)


def print_wrap_outside_cases():
    """Contrast a narrow shape in the left margin with a square spanning the text column."""
    for origin in ('neg', 'margin', 'page'):
        yield from _vertical_offsets(1040, origin, 'sq')
        if origin != 'page':
            yield from _vertical_offsets(1040, origin, 'bt')


def _vertical_offsets(x, origin, wrap):
    shifts = ((0, 0, 0), (-633, 0, 0), (-318, 0, 0), (-20, 0, 0), (20, 0, 0), (318, 0, 0),
              (633, 0, 0), (635, 0, 0), (0, 633, 0), (0, 0, 318), (0, 0, 317), (589, 489, 660))
    for index, offsets in enumerate(shifts):
        yield f'{origin}-{wrap}-{index}', _vertical_frame(x, origin, wrap, offsets)


def print_wrap_inside_cases():
    """Move the same narrow shape into the text column."""
    for origin in ('neg', 'margin'):
        yield from _vertical_offsets(1644, origin, 'bt')


def print_opening_priority_cases():
    """Cover the allocation of fractional cuts to openings, interiors and the final bracket."""
    for width in (8425, 8443, 8460, 8479, 8480, 8481, 8532, 8538, 8556, 8584,
                  8590, 8598, 8608, 8628, 8634, 8640, 8652, 8658, 8664, 8676):
        lines = []
        for offsets in ((4, 7, 10, 13, 14, 17), (4, 7, 10, 13, 16, 19),
                        (4, 7, 10, 13, 14, 24)):
            for marks in ('、、、、、、', '、、、、、「', '、「、、、、', '、、、「、、', '「、、、、、',
                          '、、、、「、', '、、、、「」', '、、、、」「', '、、、、、」', '、、、「「、'):
                text = ['風'] * 43 + ['）']
                for offset, mark in zip(offsets, marks):
                    text[offset] = mark
                lines.append(''.join(text))
        yield f'20-{width}', print_bracket_document(width, 20, lines)


def print_bracket_document(width, size, lines):
    """Leave enough text after each line to force a soft wrap through the bracket."""
    settings = ('<w:characterSpacingControl w:val="compressPunctuation"/><w:compat>'
                '<w:balanceSingleByteDoubleByteWidth/><w:lineWrapLikeWord6/><w:usePrinterMetrics/>'
                '<w:useWord97LineBreakRules/><w:doNotUseEastAsianBreakRules/><w:useFELayout/>'
                '<w:useAltKinsokuLineBreakRules/><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    page = section(size=f'<w:pgSz w:w="{width + 3402}" w:h="24000"/>',
                   margins='<w:pgMar w:top="1418" w:right="1701" w:bottom="1134" w:left="1701"/>')
    fmt = ('<w:rFonts w:ascii="Times New Roman" w:eastAsia="ＭＳ 明朝" '
           'w:hAnsi="Times New Roman" w:cs="Times New Roman" w:hint="eastAsia"/>'
           f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    paragraph = ('<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                 '<w:overflowPunct w:val="0"/><w:jc w:val="both"/><w:textAlignment w:val="baseline"/>'
                 f'<w:rPr>{fmt}</w:rPr>')
    body = ''.join(para(run(text + '春夏秋冬森山川空海雪', fmt), paragraph) for text in lines)
    return package(body, page, settings=settings)


def print_inner_priority_cases():
    """Vary the number and distance of stops before a closing bracket at the measure."""
    widths = {
        20: (8064, 8202, 8232, 8293, 8298, 8372, 8389, 8394, 8408, 8480,
             8538, 8556, 8581, 8628, 8634, 8652, 8658, 8664, 8676, 8682),
        21: (8357, 8453, 8530, 8537, 8573, 8609, 8613, 8677, 8842, 9017,
             9021, 9063, 9067, 9077, 9088, 9093, 9095, 9096, 9101, 9111),
    }
    for size, measures in widths.items():
        for width in measures:
            # Each punctuation blank supplies half a cell, in twips.
            full = size * 10
            deficit = 43 * full + full // 2 - width
            lines = []
            for count in range(3, 11):
                if count * (full // 2) <= deficit:
                    continue
                for start, step in ((1, 2), (2, 3), (4, 3), (5, 4)):
                    text = ['風'] * 43 + ['）']
                    for index in range(count):
                        text[start + step * index] = '、'
                    lines.append(''.join(text))
            yield f'{size}-{width}', print_bracket_document(width, size, lines)


def print_body_piece_cases():
    """Control the initial text offset, blank spacing, and equal adjacent character formats."""
    for kind in ('base', 'identical', 'three', 'constant', 'short', 'split', 'unsplit'):
        for count in (0, 1, 2, 6):
            yield f'{kind}-{count}', print_piece_document(kind, count, 'Z')


def print_piece_format(east, latin, size, spacing):
    return (f'<w:rFonts w:ascii="{latin}" w:eastAsia="{east}" w:hAnsi="{latin}" w:hint="eastAsia"/>'
            f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/><w:kern w:val="2"/>'
            f'<w:lang w:val="en-US" w:eastAsia="ja-JP"/><w:spacing w:val="{spacing}"/>')


def print_piece_flow(rows, before=''):
    page = section(size='<w:pgSz w:w="11906" w:h="16838"/>',
                   margins='<w:pgMar w:top="851" w:right="851" w:bottom="851" w:left="1474"/>')
    settings = ('<w:characterSpacingControl w:val="compressPunctuation"/><w:compat>'
                '<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    paragraph = ('<w:snapToGrid w:val="0"/><w:spacing w:after="0" w:line="400" w:lineRule="exact"/>'
                 '<w:ind w:left="720" w:hanging="766"/><w:jc w:val="left"/>')
    body = before + ''.join(para(text, paragraph) for text in rows)
    return package(body, page, settings=settings)


def print_piece_document(kind, count, lead):
    before = f'<w:p><w:r><w:t>{lead}</w:t></w:r></w:p>' * count
    middle = '山' if kind == 'short' else '山空海春夏秋冬森'
    suffix = '春夏秋冬' if kind == 'short' else '春夏秋冬の海と空に咲く桜の森の景色を歩く道'
    spacing = (3, 0, 1, 2, 4, 5, 6, -1, -2, -3)
    rows = []
    for index in range(60):
        length = 4 if kind == 'identical' else (4, 3, 6)[index % 3]
        tracking = 3 if kind in ('identical', 'three', 'constant') else spacing[index // 3 % 10]
        first = print_piece_format('ＭＳ ゴシック', 'ＭＳ ゴシック', 18, tracking)
        other = print_piece_format('ＭＳ 明朝', 'Times New Roman', 18, tracking)
        text = run('第１２号山森'[:length], first)
        if kind == 'unsplit':
            text += run(middle + suffix, other)
        elif kind == 'split':
            split = suffix.index('桜')
            text += run(middle, other) + run(suffix[:split], other) + run(suffix[split:], other)
        else:
            text += run(middle, other) + run(suffix, other)
        rows.append(text)
    return print_piece_flow(rows, before)


def print_piece_format_cases():
    """Make character formatting pages fill at different offsets from the paragraph pages."""
    mincho = 'ＭＳ 明朝'
    tail = '春夏秋冬の海と空に咲く桜の森の景色を歩く道に続く石の橋を渡る風'
    for length in (9, 16, 22):
        for kind in ('font', 'times', 'size', 'space'):
            east = mincho if kind in ('size', 'space') else 'ＭＳ ゴシック'
            first_latin = 'Times New Roman' if kind == 'times' else east
            other_latin = 'Times New Roman' if kind == 'times' else mincho
            for period in (1, 2, 3, 100):
                rows = []
                for index in range(84):
                    spacing = 1 + (index // period) % 9
                    first = print_piece_format(east, first_latin, 19 if kind == 'size' else 18,
                                               spacing + 1 if kind == 'space' else spacing)
                    other = print_piece_format(mincho, other_latin, 18, spacing)
                    text = (run('山海春風雪月'[:3 + index % 4], first)
                            + run('春風と夕陽静かな海辺'[:5 + index % 5], other)
                            + run(tail[:length], other))
                    rows.append(text)
                yield f'{kind}-{period}-{length}', print_piece_flow(rows)


def print_piece_prefix_cases():
    """Vary the length and count of plain paragraphs before changes of tracking."""
    for count in (1, 3, 4, 5, 6, 7, 8, 9):
        for length in (1, 2, 3, 4, 5, 6, 9, 12, 15):
            yield f'split-{count}-{length}', print_piece_document('split', count, '山' * length)


def print_piece_object_cases():
    """Measure the first text boundary after a paragraph, a table, a picture or a link."""
    _, _, paragraph, _, table, picture = print_piece_parts()
    link = para('<w:hyperlink w:anchor="field">' + run('z') + '</w:hyperlink>', paragraph)
    for label, prefix in (('plain', para('', paragraph)), ('tab', table),
                          ('image', picture), ('link', link)):
        lengths = (15, 55, 92, 104, 109, 113, 117, 122, 125, 126, 127, 132, 150) if label == 'link' else range(119, 125)
        yield from print_piece_lengths(label, prefix, lengths)


def print_piece_parts():
    size = '<w:pgSz w:w="11906" w:h="16838"/>'
    margins = '<w:pgMar w:top="900" w:right="750" w:bottom="900" w:left="1350"/>'
    paragraph = '<w:spacing w:line="300" w:lineRule="exact" w:after="0"/>'
    continuous = section('<w:type w:val="continuous"/>', size=size, margins=margins)
    table = ('<w:tbl><w:tblPr><w:tblW w:type="dxa" w:w="3000"/></w:tblPr>'
             '<w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr>'
             '<w:tcW w:type="dxa" w:w="3000"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>')
    picture = para(_inline_shape(1, 97800, 101600, 0, 0, ''), paragraph)
    return size, margins, paragraph, continuous, table, picture


def print_piece_lengths(label, prefix, lengths):
    size, margins, paragraph, _, _, _ = print_piece_parts()
    page = section(size=size, margins=margins)
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    fmt = '<w:rFonts w:ascii="Cambria" w:hAnsi="Cambria"/><w:sz w:val="20"/>'
    for lead in (8, 9):
        for length in lengths:
            body = prefix + para(run('b' * lead, fmt) + run('a' * length, fmt), paragraph)
            yield f'{label}-{lead}-{length}', package(body, page, settings=settings)


def print_piece_controls_cases():
    """Count row and cell ends and compare repeated inline and section controls."""
    _, _, paragraph, continuous, table, picture = print_piece_parts()
    cell = '<w:tc>' + table.split('<w:tc>')[1].split('</w:tc>')[0] + '</w:tc>'
    row = '<w:tr>' + cell + '</w:tr>'
    grid = '<w:gridCol w:w="3000"/>'
    pairs = (('row', table.replace(row, row * 2)),
             ('col', table.replace(grid, grid * 2).replace(cell, cell * 2)),
             ('box', picture + para(_inline_shape(2, 97800, 101600, 0, 0, ''), paragraph)))
    for name, prefix in pairs:
        yield from print_piece_lengths(name, prefix, range(119, 125))
    yield from print_piece_lengths('sect', para('', paragraph + continuous), range(111, 121))


def print_piece_section_cases():
    """Apply the same section before, after, and within a five-character paragraph."""
    _, _, paragraph, continuous, _, _ = print_piece_parts()
    mark = para('', paragraph + continuous)
    text = para(run('fghij'), paragraph)
    yield from print_piece_lengths('double', mark * 2, (105, 107, 108, 109, 110))
    yield from print_piece_lengths('new', mark.replace('continuous', 'nextPage'), range(115, 118))
    yield from print_piece_lengths('words', mark.replace('</w:p>', run('fghij') + '</w:p>'), range(112, 116))
    for name, prefix in (('before', text + mark), ('after', mark + text)):
        yield from print_piece_lengths(name, prefix, range(111, 115))


def print_space_before_stop_cases():
    """Move a Western blank immediately before the final Japanese word through the wrap edge."""
    mincho = 'ＭＳ 明朝'
    fallback = 'Arial Unicode MS'
    for key, latin, east in (('uni', fallback, fallback), ('times', 'Times New Roman', mincho),
                             ('ms', mincho, mincho), ('arial', 'Arial', mincho)):
        for width in (8990, 9029, 9030, 9050, 9070, 9080, 9088, 9090, 9100,
                      9110, 9120, 9130, 9140, 9149, 9150, 9160, 9180, 9210):
            yield f'{key}-{width}', print_space_before_stop(width, latin, east)


def print_space_before_stop(width, latin='Arial', east='ＭＳ 明朝', *, size=21, mode=15,
                            borders='', overflow='auto', control='default',
                            continuation=False, fractional=False):
    fmt = (f'<w:rFonts w:ascii="{latin}" w:eastAsia="{east}" w:hAnsi="{latin}" w:cs="{latin}"/>'
           f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>')
    settings = '' if control == 'default' else f'<w:characterSpacingControl w:val="{control}"/>'
    settings += ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                 f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
    left, right = ('496.8', '879.016') if fractional else ('497', '879')
    page = section(size='<w:pgSz w:w="11900" w:h="16820"/>',
                   margins=f'<w:pgMar w:top="1500" w:right="{right}" w:bottom="1500" w:left="{left}"/>')
    # Vary only the right indent, keeping the printed column origin fixed.
    indent = '1276.185' if fractional else '1276'
    end = '99.063' if fractional and width == 9149 else str(9248 - width)
    hanging = ''
    prefix = ''
    if continuation:
        hanging = 'w:hanging="1064.985" ' if fractional else 'w:hanging="1065" '
        prefix = ' １ ' + '春' * 11 + '、' + '森' * 16 + '、' + '川' * 15 + ' 空空'
    rule = 'w:line="340.962" w:lineRule="auto"' if fractional else 'w:line="340" w:lineRule="exact"'
    punct = '' if overflow == 'auto' else f'<w:overflowPunct w:val="{overflow}"/>'
    paragraph = (f'<w:widowControl w:val="0"/>{borders}{punct}'
                 f'<w:spacing w:before="0" w:after="0" {rule}/>'
                 f'<w:ind {hanging}w:left="{indent}" w:right="{end}"/>'
                 f'<w:jc w:val="both"/><w:rPr>{fmt}</w:rPr>')
    body = ''
    for mark in ('春', '。', '、'):
        lead = prefix + '夏' * 16 + mark + '風' * 25
        for ending in (' か、', ' か。', ' か春', '空か、', ' か）', ' ゆき、'):
            body += para(run(lead + ending + '月の出の森を渡る風の音', fmt), paragraph)
    return package(body, page, settings=settings)


def print_exact_border_cases():
    """Offset the top of a sequence of bordered paragraphs by individual twips."""
    for edge in ('zero', 'top', 'bottom', 'between', 'box'):
        rules = ((4, 1),) if edge == 'zero' else ((4, 1), (4, 0), (6, 2), (8, 1), (12, 1))
        for thickness, pad in rules:
            for origin in (1500, 1501, 1504, 1511):
                key = f'{edge}-{thickness}-{pad}-{origin}'
                yield key, print_exact_border(edge, thickness, pad, origin)


def print_exact_border(edge, thickness, pad, origin, before=0, after=0):
    page = section(size='<w:pgSz w:w="11900" w:h="16820"/>',
                   margins=f'<w:pgMar w:top="{origin}" w:right="879" w:bottom="1200" w:left="497"/>')
    face = 'ＭＳ 明朝'
    props = (f'<w:rFonts w:ascii="{face}" w:eastAsia="{face}" w:hAnsi="{face}"/>'
             '<w:sz w:val="21"/><w:szCs w:val="21"/>')
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    sides = {'box': ('top', 'bottom', 'between'), 'zero': ()}.get(edge, (edge,))
    rules = ''.join(f'<w:{side} w:val="single" w:sz="{thickness}" w:space="{pad}"/>' for side in sides)
    border = f'<w:pBdr>{rules}</w:pBdr>' if rules else ''
    content = (f'<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">山</w:t>'
               '<w:br/><w:t>木</w:t></w:r>')
    body = ''
    for line in (340, 340, 340, 319, 327, 360, 318, 311, 329, 310, 337, 345, 350, 363, 343, 340):
        pr = (f'<w:widowControl w:val="0"/>{border}'
              f'<w:spacing w:before="{before}" w:after="{after}" w:line="{line}" w:lineRule="exact"/>'
              f'<w:jc w:val="left"/><w:rPr>{props}</w:rPr>')
        body += para(content, pr)
    return package(body, page, settings=settings)


def print_border_spacing_cases():
    """Vary which side contributes the larger spacing at a shared paragraph border."""
    for edge in ('zero', 'bottom', 'top', 'box', 'between'):
        for origin in (1500, 1505, 1511):
            for before, after in ((0, 13), (17, 0), (15, 21), (28, 12), (60, 60)):
                key = f'{edge}-4-1-{origin}-{before}-{after}'
                yield key, print_exact_border(edge, 4, 1, origin, before, after)


def print_border_sides_cases():
    """Check visible, omitted and disabled sides with a hanging ideographic stop."""
    edges = ('top', 'left', 'bottom', 'right', 'between')
    specs = {
        'nil': 'w:val="nil" w:sz="0" w:space="0"',
        'none': 'w:val="none" w:sz="0" w:space="0"',
        'off': 'w:val="nil"',
        'single': 'w:val="single" w:sz="4" w:space="1"',
        'wide': 'w:val="nil" w:sz="8" w:space="4"',
    }
    for width in (9070, 9149):
        for key in ('empty', *edges, 'bar', 'all', 'allbar'):
            sides = {'empty': (), 'all': edges, 'allbar': (*edges, 'bar')}.get(key, (key,))
            for kind in (('nil',) if key in ('empty', 'allbar') else specs):
                rules = ''.join(f'<w:{side} {specs[kind]}/>' for side in sides)
                yield f'{key}-{kind}-{width}', print_space_before_stop(width, borders=f'<w:pBdr>{rules}</w:pBdr>')


def print_kern_after_comma_cases():
    """Move Japanese commas and adjacent symbols across a 38-cell wrap boundary."""
    page = section('<w:docGrid w:type="lines" w:linePitch="360"/>',
                   size='<w:pgSz w:w="11900" w:h="16840"/>',
                   margins='<w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701"/>')
    variants = {
        'digits': '②③④⑤', 'kanji': '地山川森', 'kana': 'かなから', 'circle': '☆◎○●',
        'kata': 'アイウエ', 'roman': 'ⅠⅡⅢⅣ', 'ordinary': '木雪天日', 'boxes': '◇□■◆',
    }
    for key, symbols in variants.items():
        line = '森か、②空と、③海の上の秋の風、④春の光とかぜ、⑤朝と花に、か'
        line = line.translate(str.maketrans(variants['digits'], symbols))
        if key == 'ordinary':
            line = ''.join('雨' if c != '、' else c for c in line)
        text = '春' * 38 + line + '7風の空の森とみどりと梅の花'
        for split, kern in ((0, 0), (0, 1), (1, 1)):
            for balanced in (0, 1):
                balance = '<w:balanceSingleByteDoubleByteWidth/>' if balanced else ''
                settings = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                            f'<w:compat>{balance}<w:useFELayout/>'
                            '<w:compatSetting w:name="compatibilityMode" '
                            'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
                for i, font in enumerate(('游明朝', 'ＭＳ 明朝')):
                    props = (f'<w:rFonts w:ascii="{font}" w:eastAsia="{font}" w:hAnsi="{font}" w:hint="eastAsia"/>'
                             '<w:sz w:val="21"/><w:szCs w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
                    if kern:
                        props += '<w:kern w:val="2"/>'
                    content = ''.join(run(c, props) for c in text) if split else run(text, props)
                    body = ''
                    for width in (8020, 8030, 8040, 8050, 8060, 8068, 8078, 8088, 8098, 8120, 8160):
                        pr = ('<w:widowControl w:val="0"/>'
                              '<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                              f'<w:ind w:left="{8498 - width}"/><w:jc w:val="both"/><w:rPr>{props}</w:rPr>')
                        body += para(content, pr)
                    yield f'{key}-{split}{kern}{balanced}{i}', package(body, page, settings=settings)


def print_piece_highlight_cases():
    """Exercise alternating run highlights across successive Word format pages."""
    for length in (9, 16, 22):
        for kind in ('tint', 'alternate', 'accent', 'shade'):
            for period in (1, 2, 3, 100):
                yield f'{kind}-{period}-{length}', highlighted_body(kind, period, length)


def highlighted_body(kind, period, length, pivot=None, adjustment=0):
    mincho = 'ＭＳ 明朝'
    tail = '春夏秋冬の海と空に咲く桜の森の景色を歩く道に続く石の橋を渡る風'
    rows = []
    for index in range(84):
        spacing = 1 + (index // period) % 9
        color = ('yellow', 'cyan', 'green')[index % 3]
        other = print_piece_format(mincho, mincho, 18, spacing)
        first = other + f'<w:highlight w:val="{color}"/>'
        if kind == 'tint':
            other = first
        elif kind == 'accent':
            other += '<w:highlight w:val="magenta"/>'
        elif kind == 'shade':
            other += '<w:color w:val="204060"/>'
        size = length + (adjustment if index == pivot else 0)
        rows.append(run('山海春風雪月'[:3 + index % 4], first)
                    + run('春風と夕陽静かな海辺'[:5 + index % 5], other)
                    + run(tail[:size], other))
    return print_piece_flow(rows)


def print_piece_mark_cases():
    """Move a paragraph mark one code unit at a time across a format boundary."""
    for offset in range(-8, 10):
        for pivot in (38, 41, 42, 43):
            yield f'p{pivot}-a{offset + 8}', highlighted_body('accent', 100, 22, pivot, offset)


def print_box_inset_cases():
    """Shift each box by one twip to expose the two stages of printer rounding."""
    offsets = ((0, 0, 0), (0, 20, 0), (0, 34, 0), (0, 0, 20),
               (20, 0, 0), (40, 20, 0), (41, 19, 36), (144, 41, -5))
    for story in (0, 1):
        for style in ('pg', 'ms', 'latin'):
            for inset, left, first in offsets:
                name = f'{style}-{story}-{inset}-{left}-{first}'
                yield name, print_box_inset_document(inset, left, first, style, story)


def print_box_inset_document(inside, indent, extra, style, story):
    from generate_windows_shape_wrap_distance_cases import SHAPE_NS, shape_graphic

    page = section(
        '', size='<w:pgSz w:w="11900" w:h="16840"/>',
        margins='<w:pgMar w:top="1320" w:right="620" w:bottom="580" w:left="660" w:header="720" w:footer="311"/>',
        references='<w:footerReference w:type="default" r:id="foot"/>' if story else '')
    settings = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
              'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    wp = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    font = 'ＭＳ Ｐゴシック' if style == 'pg' else 'ＭＳ 明朝' if style == 'ms' else 'Cambria'
    face = (f'<w:rFonts w:ascii="{font}" w:eastAsia="{font}" w:hAnsi="{font}" w:hint="eastAsia"/>'
          '<w:spacing w:val="-2"/><w:sz w:val="16"/><w:szCs w:val="16"/>')
    t = '春日と月と夏の海辺の砂丘（空の光と波（風の音）秋冬' if style != 'latin' else 'The winter light glows'
    text = run(t, face) + run('）' if style != 'latin' else 'Z', face.replace('w:val="-2"', 'w:val="-10"'))
    pr = ('<w:spacing w:line="201" w:lineRule="exact" w:before="0" w:after="0"/>'
        f'<w:ind w:left="{indent}" w:firstLine="{extra}"/>')
    template = shape_graphic('textbox')
    left = template.index('<w:txbxContent>') + len('<w:txbxContent>')
    template = template[:left] + para(text, pr) + template[template.index('</w:txbxContent>'):]
    template = template.replace('cx="1219200" cy="609600"', 'cx="3302000" cy="203200"')
    template = template.replace('lIns="127000" tIns="88900" rIns="127000" bIns="88900"', f'lIns="{inside * 635}" tIns="0" rIns="0" bIns="0"')
    boxes = ''
    for i in range(28):
        x = (1184 + i) * 635
        y = (1350 + i * 465) * 635
        boxes += (f'<w:r><w:drawing xmlns:wp="{wp}" xmlns:wps="{SHAPE_NS}">'
            f'<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="{i + 10}" '
             'behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/>'
            f'<wp:positionH relativeFrom="page"><wp:posOffset>{x}</wp:posOffset></wp:positionH>'
            f'<wp:positionV relativeFrom="page"><wp:posOffset>{y}</wp:posOffset></wp:positionV>'
             '<wp:extent cx="3302000" cy="203200"/><wp:effectExtent l="0" t="0" r="0" b="0"/>'
            f'<wp:wrapNone/><wp:docPr id="{i + 1}" name="Box {i}"/><wp:cNvGraphicFramePr/>'
            f'{template}</wp:anchor></w:drawing></w:r>')
    anchors = para(boxes, '<w:spacing w:line="41" w:lineRule="exact"/>')
    return package(para('') if story else anchors, page, settings=settings,
                   stories={'foot': ('footer', anchors)} if story else None)


def print_nested_alignment_cases():
    """Switch the nested table's anchor and move the host between parent cells."""
    parents = [(1474, 7130, False, 99), (1474, 7130, True, 99), (1174, 6130, False, 180),
               (1134, 6130, False, 0, 15, 0, 0), (1474, 7130, False, 99, 14)]
    for anchor in ('margin', 'page', 'text'):
        for position in ('center', 'right', 'left', 'abs'):
            for i, parent in enumerate(parents):
                yield f'{anchor}-{position}-{i}', _nested_table_document(anchor, position, *parent)


def _nested_table_document(anchor, position, origin, width, reverse, pad, mode=15, border=6,
                           child_pad=99, blank_lines=2, y=23, height=1, after='光'):
    page = section(size='<w:pgSz w:w="11906" w:h="16838"/>',
                   margins=f'<w:pgMar w:top="851" w:right="851" w:bottom="851" w:left="{origin}"/>')
    fmt = '<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/><w:sz w:val="20"/>'
    settings = ('<w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" '
                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')

    def paragraph(text=''):
        pr = f'<w:spacing w:before="0" w:after="0" w:line="300" w:lineRule="exact"/><w:rPr>{fmt}</w:rPr>'
        return para(run(text, fmt) if text else '', pr)

    def table(cells, floating=False):
        x = f'w:tblpXSpec="{position}"' if position != 'abs' else 'w:tblpX="277"'
        pos = ('<w:tblpPr w:leftFromText="142" w:rightFromText="142" w:vertAnchor="text" '
               f'w:horzAnchor="{anchor}" {x} w:tblpY="{y}"/>') if floating else ''
        inset = child_pad if floating else pad
        indent = '' if floating else '<w:tblInd w:w="99" w:type="dxa"/>'
        borders = ''
        if border:
            sides = ('top', 'left', 'bottom', 'right', 'insideH', 'insideV')
            rules = ''.join(f'<w:{s} w:val="single" w:sz="{border}"/>' for s in sides)
            borders = f'<w:tblBorders>{rules}</w:tblBorders>'
        margins = ''.join(f'<w:{s} w:w="{inset}" w:type="dxa"/>' for s in ('left', 'right'))
        props = (f'{pos}<w:tblW w:w="0" w:type="auto"/>{indent}{borders}'
                 f'<w:tblLayout w:type="fixed"/><w:tblCellMar>{margins}</w:tblCellMar>')
        grid = ''.join(f'<w:gridCol w:w="{w}"/>' for w, _ in cells)
        row = ''.join(f'<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/></w:tcPr>{t}</w:tc>' for w, t in cells)
        rows = f'<w:tr>{row}</w:tr>' * (height if floating else 1)
        return f'<w:tbl><w:tblPr>{props}</w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>'

    child = table([(3420, paragraph('月')), (1620, paragraph('星'))], floating=True)
    host = paragraph('森') + child + paragraph() * blank_lines + paragraph(after)
    cells = [(2410, paragraph('雪')), (width, host)]
    if reverse:
        cells.reverse()
    return package(table(cells) + paragraph('丘'), page, settings=settings)


def print_nested_order_cases():
    """Check parent text, a floating child and following paragraphs in print order."""
    hosts = [('full', 6130, 'center'), ('mid', 7130, 'center'), ('start', 7130, 'left'), ('end', 7130, 'right')]
    for name, width, position in hosts:
        for blanks in (0, 1, 2, 3, 5):
            for rows, y in ((1, 0), (1, 23), (1, 320), (3, 23), (3, 0)):
                yield f'{name}-{blanks}-{rows}-{y}', _nested_table_document(
                    'margin', position, 1474, width, False, 99, blank_lines=blanks, y=y, height=rows)
        for length in (3, 8, 20):
            yield f'{name}-lead-{length}', _nested_table_document(
                'margin', position, 1474, width, False, 99, blank_lines=0, after='光' + '山' * (length - 1))


def print_cell_rule_cases():
    """Move a fixed column by one twip across the 600 dpi dot boundaries."""
    from itertools import product

    for left, border, pad in product(range(1700, 1706), (0, 2, 4, 6, 8, 12), (0, 108)):
        yield f'edge-{left}-{border}-{pad}', _cell_rule_table(left, border, pad)
    for kind, border, pad, indent in product(('two', 'both', 'mix'), (0, 2, 4, 6), (0, 108), (0, 67)):
        yield f'{kind}-{border}-{pad}-{indent}', _cell_rule_table(1701, border, pad, indent, kind)


def _cell_rule_table(left, border, pad, indent=0, kind='edge', alignment='left', mode=15,
                     right=None, edges=None, nil_first=False):
    page = section('<w:docGrid w:type="lines" w:linePitch="360"/>',
                   size='<w:pgSz w:w="11900" w:h="16840"/>',
                   margins=f'<w:pgMar w:top="850" w:right="1000" w:bottom="850" w:left="{left}"/>')
    fmt = ('<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/>'
           '<w:sz w:val="24"/><w:szCs w:val="24"/>')
    settings = ('<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')

    def rule(side, width):
        value = 'single' if width else 'nil'
        return f'<w:{side} w:val="{value}" w:sz="{width}" w:space="0" w:color="000000"/>'

    sides = ('top', 'left', 'bottom', 'right', 'insideH', 'insideV')
    rules = ''.join(rule(side, border) for side in sides) if border else ''
    borders = f'<w:tblBorders>{rules}</w:tblBorders>' if rules else ''
    tbl_indent = '' if indent is None else f'<w:tblInd w:w="{indent}" w:type="dxa"/>'
    margins = (0, pad, 0, pad if right is None else right)
    padding = ''.join(f'<w:{k} w:w="{v}" w:type="dxa"/>' for k, v in zip(sides, margins))
    props = ('<w:tblPr><w:tblW w:w="0" w:type="auto"/>'
             f'<w:jc w:val="{alignment}"/>{tbl_indent}{borders}<w:tblLayout w:type="fixed"/>'
             f'<w:tblCellMar>{padding}</w:tblCellMar></w:tblPr>')
    cell_rules = rules if kind in ('both', 'mix') or nil_first else ''
    text = '花12,345円' if kind in ('mix', 'two') else '春夏秋'
    height, alignments, valign = 300, ('left', 'right', 'center'), ''
    if nil_first:
        text = '12,345,678円'
        height, alignments, valign = 282, ('left', *alignments), '<w:vAlign w:val="center"/>'

    body = ''
    for delta in range(-5, 7):
        widths = (6105 + delta, 2385) if kind == 'two' else (2805 + delta, 2790, 2895)
        grid = ''.join(f'<w:gridCol w:w="{w}"/>' for w in widths)
        rows = ''
        for row_index, align in enumerate(alignments):
            pr = (f'<w:jc w:val="{align}"/><w:spacing w:before="0" w:after="0" '
                  f'w:line="{height}" w:lineRule="exact"/><w:rPr>{fmt}</w:rPr>')
            row = ''
            for i, (w, label) in enumerate(zip(widths, ('山', text, '水'))):
                lines = cell_rules
                if nil_first and row_index == 0:
                    lines = ''.join(f'<w:{side} w:val="nil"/>' for side in sides[:4])
                if edges is not None:
                    lines = rule('left', edges[i]) + rule('right', edges[i + 1])
                tc_borders = f'<w:tcBorders>{lines}</w:tcBorders>' if lines else ''
                row += (f'<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/>{tc_borders}{valign}</w:tcPr>'
                        f'{para(run(label, fmt), pr)}</w:tc>')
            rows += f'<w:tr>{row}</w:tr>'
        body += f'<w:tbl>{props}<w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>'
        body += para('', '<w:spacing w:before="0" w:after="0" w:line="80" w:lineRule="exact"/>')
    return package(body, page, settings=settings)


def print_punctuation_language_cases():
    """Keep the font fixed while changing the East Asian language of all 144 pairs."""
    page = section(size='<w:pgSz w:w="11900" w:h="16840"/>',
                   margins='<w:pgMar w:top="960" w:right="1200" w:bottom="960" w:left="1200"/>')
    marks = '（「）」。、．，・：；秋'
    groups = ['山' + a + b + '空' for a in marks for b in marks]
    lines = [''.join(groups[j:j + 4]) for j in range(0, len(groups), 4)]
    for i, font in enumerate(('ＭＳ 明朝', '游明朝', 'ＭＳ ゴシック', 'メイリオ')):
        for mode in (14, 15):
            settings = ('<w:characterSpacingControl w:val="compressPunctuation"/>'
                        '<w:compat><w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                        '<w:compatSetting w:name="compatibilityMode" '
                        f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
            for lang in ('none', 'ja-JP', 'zh-CN', 'zh-TW', 'ko-KR', 'en-US', 'latin'):
                if mode == 14 and lang not in ('none', 'ja-JP'):
                    continue
                if lang == 'none':
                    language = ''
                elif lang == 'latin':
                    language = '<w:lang w:val="ja-JP"/>'
                else:
                    language = f'<w:lang w:val="en-US" w:eastAsia="{lang}"/>'
                props = (f'<w:rFonts w:ascii="{font}" w:eastAsia="{font}" w:hAnsi="{font}" w:hint="eastAsia"/>'
                         f'<w:sz w:val="21"/><w:szCs w:val="21"/>{language}<w:kern w:val="2"/>')
                pr = ('<w:widowControl w:val="0"/>'
                      '<w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'
                      f'<w:jc w:val="left"/><w:rPr>{props}</w:rPr>')
                body = ''.join(para(run(line, props), pr) for line in lines)
                yield f'f{i}-{mode}-{lang}', package(body, page, settings=settings)


def print_asymmetric_rule_cases():
    """Distinguish the two cell margins from the sum of the shared vertical rules."""
    edges = [(0, 2, 6, 0), (3, 6, 2, 7), (7, 5, 9, 2), (2, 5, 2, 8), (6, 3, 6, 2),
             (6, 0, 2, 0), (6, 7, 3, 0), (8, 10, 11, 4), (2, 3, 4, 5), (4, 9, 5, 4)]
    margins = [(0, 0), (0, 108), (108, 0), (1, 2), (3, 4), (6, 9), (12, 6), (7, 7), (9, 9), (108, 108)]
    for index, widths in enumerate(edges):
        for left, right in margins:
            yield f'b{index}-{left}-{right}', _cell_rule_table(1701, 0, left, right=right, edges=widths)


def print_legacy_grid_cases():
    """Compare aligned fixed grids with explicit zero and nonzero indents."""
    from itertools import product

    borders = (0, 2, 3, 4, 6, 11)
    for align, border, pad, indent in product(('left', 'center', 'right'), borders, (0, 13, 108), (0, 67)):
        yield f'{align}-{border}-{pad}-{indent}', _cell_rule_table(
            1701, border, pad, indent, alignment=align, mode=14)
    for mode, border in product((14, 15), borders):
        yield f'margin{mode}-{border}-108-0', _cell_rule_table(1704, border, 108, mode=mode)


def print_grid_indent_cases():
    """Distinguish no indent from an explicit indent with unequal cell margins."""
    from itertools import product

    margins = [(0, 13, 108), (2, 108, 13), (3, 0, 0), (6, 3, 9), (6, 0, 12), (11, 17, 0)]
    for align, mode, index, explicit in product(('left', 'center', 'right'), (11, 12, 14, 15), range(6), (0, 1)):
        border, left, right = margins[index]
        yield f'{align}-{mode}-{index}-{explicit}', _cell_rule_table(
            1701, border, left, 67 if explicit else None, alignment=align, mode=mode, right=right)


def print_cell_records_cases():
    """Move a run boundary across a cell end, row end and print record."""
    from itertools import product

    page = section(size='<w:pgSz w:w="11906" w:h="16838"/>',
                   margins='<w:pgMar w:top="850" w:left="743" w:bottom="900" w:right="1130"/>')
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    props = '<w:spacing w:line="233" w:lineRule="exact" w:before="0" w:after="0"/>'
    table = '<w:tblPr><w:tblW w:type="dxa" w:w="9900"/><w:tblLayout w:type="fixed"/></w:tblPr>'
    for columns, key, n, mark, lead in product(range(1, 7), ('plain', 'jp'), (1, 5), (1, 0), (0, 23)):
        font, first, second, count = ('ＭＳ 明朝', '森', '空', 40) if key == 'jp' else ('Cambria', 'q', 'k', 78)
        fmt = f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="{font}" w:cs="{font}"/><w:sz w:val="18"/>'
        style = props + (f'<w:rPr>{fmt}</w:rPr>' if mark else '')
        before = para(run('f' * lead, fmt), style) if lead else ''
        width = 9900 // columns
        grid = '<w:tblGrid>' + f'<w:gridCol w:w="{width}"/>' * columns + '</w:tblGrid>'
        text = run(first * n, fmt) + run(second * (count // columns - n), fmt)
        cell = f'<w:tc><w:tcPr><w:tcW w:type="dxa" w:w="{width}"/></w:tcPr>{para(text, style)}</w:tc>'
        row = '<w:tr>' + cell * columns + '</w:tr>'
        body = before + f'<w:tbl>{table}{grid}{row * 32}</w:tbl>'
        yield f'{key}-{n}-{columns}-{mark}-{lead}', package(body, page, settings=settings)


def print_link_gaps_cases():
    """Exercise internal fields separated by empty, odd and even text lengths."""
    from itertools import product

    page = section(size='<w:pgSz w:w="11906" w:h="16838"/>',
                   margins='<w:pgMar w:top="900" w:right="750" w:bottom="900" w:left="1350"/>')
    settings = ('<w:compat><w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    props = '<w:spacing w:line="245" w:lineRule="exact" w:after="0"/>'
    face = '<w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:eastAsia="Cambria" w:cs="Cambria"/><w:sz w:val="21"/>'
    line = para(run('k', face) * 295, props)
    normal = para(run('a'), props)
    formats = {
        'color': '<w:color w:val="234567"/>',
        'lang': '<w:lang w:val="en-US"/>',
        'sz': '<w:sz w:val="26"/>',
        'bold': '<w:b/>',
        'style': '<w:rStyle w:val="Hyperlink"/>',
    }

    def sample(count, prior, size, style):
        before = int(style != 'plain')
        gap = para(run('m' * size), props) if size else f'<w:p><w:pPr>{props}</w:pPr></w:p>'
        fmt = formats.get(style, '')
        first = para('<w:hyperlink w:anchor="aaaaa">' + run('z', fmt) + '</w:hyperlink>', props)
        again = para('<w:hyperlink w:anchor="bbbbb">' + run('g', fmt) + '</w:hyperlink>', props)
        body = normal * before + first + (gap * prior + again) * (count - 1)
        body += normal * (29 - before - (count - 1) * prior - count)
        return package(body + line, page, settings=settings)

    for count, prior, size in product((2, 3), (1, 3, 6), (0, 1, 2, 3, 6, 14)):
        yield f'n{count}-p{prior}-s{size}-plain', sample(count, prior, size, 'plain')
    for style, prior, count in product(formats, (0, 1, 5), (1, 2, 3)):
        yield f'n{count}-p{prior}-s1-{style}', sample(count, prior, 1, style)


def print_eq_enclosure_cases():
    """Vary the prefix, argument order and sizes at each Windows EQ boundary."""
    from itertools import product
    import re

    def instruction(value, properties=''):
        mark = f'<w:rPr>{properties}</w:rPr>' if properties else ''
        return f'<w:r>{mark}<w:instrText xml:space="preserve">{value}</w:instrText></w:r>'

    def field(kind):
        return f'<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>'

    page = section(size='<w:pgSz w:w="11906" w:h="29500"/>',
                   margins='<w:pgMar w:top="1418" w:right="1701" w:bottom="1701" '
                           'w:left="1701" w:header="851" w:footer="992"/>')
    settings = ('<w:defaultTabStop w:val="709"/><w:compat>'
                '<w:balanceSingleByteDoubleByteWidth/><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    spacing = '<w:spacing w:before="0" w:after="0" w:line="640" w:lineRule="exact"/>'
    hint = '<w:rFonts w:hint="eastAsia"/>'
    opening = field('begin') + instruction(' ') + instruction(r'eq \o\ac(', hint)
    variants = product(('ＭＳ 明朝', '游明朝'), (18, 20, 21, 22, 24, 28), (False, True), range(4))
    for i, (face, size, text_first, prefix) in enumerate(variants):
        props = (f'<w:rFonts w:ascii="Century" w:eastAsia="{face}" w:hAnsi="Century" '
                 f'w:hint="eastAsia"/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
                 '<w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        closing = instruction(')', hint) + (field('separate') if prefix == 3 else '') + field('end')
        body = ''
        for height in range(13, 46):
            circle = instruction('○', f'<w:rFonts w:ascii="{face}" w:hint="eastAsia"/>'
                                 f'<w:position w:val="0"/><w:sz w:val="{height}"/>')
            text = instruction('印', hint)
            first, second = (text, circle) if text_first else (circle, text)
            overlay = opening + first + instruction(',', hint) + second + closing
            body += para(run('左' + '羊' * prefix, props) + overlay + run('中', props), spacing)
        parts = package(body, page, settings=settings)
        styles = re.sub(r'<w:rPr>.*?</w:rPr>', f'<w:rPr>{props}</w:rPr>', parts['word/styles.xml'])
        parts['word/styles.xml'] = styles.replace(
            '<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>', '')
        yield f'd{i:03}', parts


def print_list_suffix_cases():
    """A generated separator and a literal label space choose different ascents."""
    from itertools import product
    import re

    faces = ('ＭＳ 明朝', '游ゴシック', 'Meiryo UI')
    patterns = (
        ('(%1)', '第%1', '%1条', '%1．', '第%1)', '(%1）', '%1　', '%1 '),
        ('第%1項　', '第%1項', '%1項a', '第%1a', '%1項a。', '%1　a', 'あ%1いa', '%1　 '),
        ('%1　a', '1%1', '第%1', '%1　(', '1　%1', '%1　', 'a%1a', 'a%1a。'),
    )
    settings = ('<w:defaultTabStop w:val="709"/><w:compat>'
                '<w:balanceSingleByteDoubleByteWidth/><w:doNotExpandShiftReturn/><w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                'w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>')
    defaults = ('<w:rFonts w:ascii="Times New Roman" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝"/>'
                '<w:sz w:val="21"/><w:szCs w:val="21"/>'
                '<w:lang w:val="en-US" w:eastAsia="ja-JP" w:bidi="ar-SA"/>')
    variants = product(faces, (False, True), (False, True), range(3), ('space', 'tab'))
    for i, (face, fixed_label, grid, kind, suffix) in enumerate(variants):
        page = section(properties='<w:docGrid w:type="lines" w:linePitch="360"/>' if grid else '',
                       size='<w:pgSz w:w="11906" w:h="16837"/>',
                       margins='<w:pgMar w:top="1887" w:right="1592" w:bottom="1887" '
                               'w:left="1592" w:header="851" w:footer="992"/>')
        label = faces[0] if fixed_label else face
        fmt = 'decimalFullWidth' if kind == 2 else 'decimal'
        face_props = f'<w:rFonts w:eastAsia="{face}" w:hAnsi="{face}"/>'
        body = definitions = refs = ''
        for n, pattern in enumerate(patterns[kind], 1):
            definitions += (
                f'<w:abstractNum w:abstractNumId="{n}"><w:multiLevelType w:val="singleLevel"/>'
                f'<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/>'
                f'<w:suff w:val="{suffix}"/><w:lvlText w:val="{pattern}"/><w:lvlJc w:val="left"/>'
                '<w:pPr><w:ind w:left="806" w:right="0"/></w:pPr>'
                f'<w:rPr><w:rFonts w:ascii="Times New Roman" w:eastAsia="{label}" w:hAnsi="{label}"/>'
                '</w:rPr></w:lvl></w:abstractNum>')
            refs += f'<w:num w:numId="{n}"><w:abstractNumId w:val="{n}"/></w:num>'
            mark = f'<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{n}"/></w:numPr>'
            body += ''.join(para(run(text, face_props), mark) for text in ('朝の散歩', 'ABC', 'job'))
            body += para(run('day', face_props))
        parts = package(body, page, settings=settings, numbering=definitions + refs)
        styles = parts['word/styles.xml'].replace(
            '<w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>', '')
        parts['word/styles.xml'] = re.sub(
            r'<w:rPr>.+?</w:rPr>', f'<w:rPr>{defaults}</w:rPr>', styles, count=1)
        yield f'd{i:03}', parts


def print_tab_successor_cases():
    """Right and center stops followed by a close, explicit or default tab."""
    from itertools import product
    import re

    face = ('<w:rFonts w:ascii="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:hint="eastAsia"/>'
            '<w:sz w:val="21"/><w:szCs w:val="21"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    defaults = ('<w:rFonts w:ascii="Calibri" w:eastAsia="Calibri" w:hAnsi="Calibri"/>'
                '<w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
    page = section(size='<w:pgSz w:w="11906" w:h="20800"/>',
                   margins=('<w:pgMar w:top="1701" w:right="737" w:bottom="577" w:left="737" '
                            'w:header="350" w:footer="259"/>'))
    tab = '<w:r><w:tab/></w:r>'
    kinds = ('center', 'right')
    for i, (mode, first, second) in enumerate(product((14, 15), kinds, kinds)):
        settings = ('<w:defaultTabStop w:val="709"/><w:compat><w:useFELayout/>'
                    '<w:compatSetting w:name="compatibilityMode" '
                    f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')
        body = ''
        for distance, count in product((30, 300, 882, 2600), (2, 3, 8)):
            props = (f'<w:tabs><w:tab w:val="{first}" w:pos="6116"/>'
                     f'<w:tab w:val="{second}" w:pos="{6116 + distance}"/></w:tabs>'
                     '<w:spacing w:before="0" w:after="0" w:line="330" w:lineRule="exact"/>')
            label = run('春' + '夏' * (count - 1), face)
            for blank in ('', '　', '　　', ' '):
                gap = run(blank, face) if blank else ''
                body += para(tab + label + gap + tab + run('秋', face), props)
        parts = package(body, page, settings=settings)
        styles = re.sub(r'<w:rPr>.*?</w:rPr>', f'<w:rPr>{defaults}</w:rPr>', parts['word/styles.xml'])
        parts['word/styles.xml'] = styles.replace(
            '<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>', '')
        yield f'd{i:03}', parts


def print_page_field_spaces_cases():
    """Hold the visible digits fixed while varying their source, story and font."""
    def settings(mode, balanced):
        flag = '<w:balanceSingleByteDoubleByteWidth/>' if balanced else ''
        return (f'<w:compat>{flag}<w:useFELayout/>'
                '<w:compatSetting w:name="compatibilityMode" '
                f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')

    def digit(code, face):
        if not code:
            return run('1', face)
        return ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                f'<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>'
                '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'
                + run('1', face) + '<w:r><w:fldChar w:fldCharType="end"/></w:r>')

    def cases(label, options, font, stories, hint=False):
        attr = ' w:hint="eastAsia"' if hint else ''
        face = (f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="{font}"{attr}/>'
                '<w:sz w:val="20"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/>')
        for kind, first, second in [('literal', '', ''), ('page', 'PAGE', ''),
                                    ('total', '', 'NUMPAGES'), ('both', 'PAGE', 'NUMPAGES')]:
            content = para(digit(first, face) + run(' / ', face) + digit(second, face))
            for story in stories:
                name = f'{story}-{label}-{kind}'
                if story == 'body':
                    yield name, package(content, settings=options)
                else:
                    key = story + '1'
                    page = section(references=reference(story, key))
                    yield name, package('<w:p/>', page, settings=options, stories={key: (story, content)})

    for mode in (14, 15):
        for spacing in ('regular', 'balanced'):
            yield from cases(f'{mode}-{spacing}', settings(mode, spacing == 'balanced'),
                             'ＭＳ Ｐゴシック', ('body', 'header', 'footer'))

    # Keep both hint settings as controls for the same Latin and East Asian font.
    # Measure these in a fresh session to avoid fallback from earlier documents.
    for name, font in [('arial', 'Arial'), ('century', 'Century'),
                       ('times', 'Times New Roman'), ('courier', 'Courier New')]:
        for hint in (False, True):
            label = name + ('-hint' if hint else '-plain')
            yield from cases(label, settings(15, True), font, ('footer',), hint)

    # The field delimiters and the result have the same face in these tests.
    def counter(kind, style):
        return (f'<w:r><w:rPr>{style}</w:rPr><w:fldChar w:fldCharType="begin"/></w:r>'
                f'<w:r><w:rPr>{style}</w:rPr><w:instrText>{kind}</w:instrText></w:r>'
                f'<w:r><w:rPr>{style}</w:rPr><w:fldChar w:fldCharType="separate"/></w:r>'
                + run('1', style) + f'<w:r><w:rPr>{style}</w:rPr><w:fldChar w:fldCharType="end"/></w:r>')

    page = section('<w:docGrid w:type="lines" w:linePitch="360"/>',
                   '<w:pgSz w:w="11906" w:h="16838"/>',
                   '<w:pgMar w:top="1701" w:right="1701" w:bottom="1701" w:left="1701" '
                   'w:header="851" w:footer="992" w:gutter="0"/>', reference('footer', 'footer1'))

    def footer(text, props, options):
        return package('<w:p/>', page, settings=options, stories={'footer1': ('footer', para(text, props))})

    # Vary the widths on either side of the live digits. The leading
    # blank also changes how Word rounds a centered line.
    for family, latin, east in [('yu', '游明朝', '游明朝'), ('udp', 'BIZ UDPゴシック', 'BIZ UDPゴシック'),
                                ('pg', 'ＭＳ Ｐゴシック', 'ＭＳ Ｐゴシック'), ('times', 'Times New Roman', 'ＭＳ 明朝'),
                                ('arial', 'Arial', 'ＭＳ 明朝'), ('meiryo', 'メイリオ', 'メイリオ')]:
        style = (f'<w:rFonts w:ascii="{latin}" w:hAnsi="{latin}" w:eastAsia="{east}"/>'
                 '<w:kern w:val="2"/><w:sz w:val="21"/><w:lang w:val="ja-JP" w:eastAsia="ja-JP"/>')
        for bold in (False, True):
            digits = ('<w:b/>' if bold else '') + style
            for align in ('left', 'center', 'right'):
                props = f'<w:snapToGrid w:val="0"/><w:jc w:val="{align}"/>'
                for lead in (0, 1):
                    key = f'counter-{family}-{int(bold)}-{align}-{lead}'
                    content = ((run(' ', style) if lead else '') + counter('PAGE', digits)
                               + run(' / ', style) + counter('NUMPAGES', digits))
                    yield key, footer(content, props, settings(14, True))

    # In an auto-width frame the natural width must include the same
    # spaces as the final line or the closing dash moves down a line.
    for family, latin in [('times', 'Times New Roman'), ('calibri', 'Calibri'),
                          ('yu', '游明朝'), ('arial', 'Arial')]:
        style = (f'<w:rFonts w:ascii="{latin}" w:hAnsi="{latin}" w:eastAsia="ＭＳ 明朝"/>'
                 '<w:kern w:val="0"/><w:sz w:val="24"/>')
        for width, twips in [('none', 0), ('auto', 0), ('fixed', 1200), ('tight', 656)]:
            size = f' w:w="{twips}"' if twips else ''
            frame = '' if width == 'none' else (f'<w:framePr{size} w:wrap="auto" w:vAnchor="text" '
                                                'w:hAnchor="margin" w:xAlign="center" w:y="1"/>')
            props = frame + '<w:autoSpaceDE w:val="0"/><w:autoSpaceDN w:val="0"/><w:jc w:val="center"/>'
            for balance in (False, True):
                name = f'box-{family}-{width}-{int(balance)}'
                content = run('- ', style) + counter('PAGE', style) + run(' -', style)
                yield name, footer(content, props, settings(15, balance))


def line_spacing_cases():
    fonts = (('times', ''), ('arial', '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>'),
             ('courier', '<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'))
    for name, font in fonts:
        body = ''.join(
            para(run(f'{size / 2:g}pt ' + words(36, size), f'{font}<w:sz w:val="{size}"/>'),
                 f'<w:spacing w:line="{line}" w:lineRule="auto"/>')
            for size in (16, 21, 24, 28, 36) for line in (240, 276, 360))
        yield f'auto-{name}', package(body)
    body = ''.join(
        para(run(f'{rule} {line} ' + words(36, line), f'<w:sz w:val="{size}"/>'),
             f'<w:spacing w:line="{line}" w:lineRule="{rule}"/>')
        for rule in ('exact', 'atLeast') for line in (200, 240, 300, 480) for size in (20, 28))
    yield 'exact-at-least', package(body)
    body = (para(run('Small ') + run('big ', '<w:sz w:val="56"/>') + run(words(50)))
            + para(run(words(30)) + run(' Arial tall ', '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="44"/>')
                   + run(words(30, 4)))
            + para(run(words(50)) + run(' end big', '<w:sz w:val="56"/>'))
            + f'<w:p><w:pPr><w:rPr><w:sz w:val="72"/></w:rPr></w:pPr>{run("Large paragraph mark only")}</w:p>'
            + para(words(12)) + '<w:p><w:pPr><w:rPr><w:sz w:val="72"/></w:rPr></w:pPr></w:p>' + para(words(12, 2))
            + '<w:p><w:pPr><w:rPr><w:sz w:val="8"/></w:rPr></w:pPr></w:p>' + para(words(12, 4)))
    yield 'mixed-runs', package(body)
    body = ''.join(
        para(f'Spacing {before}/{after} ' + words(12, before + after), f'<w:spacing w:before="{before}" w:after="{after}"/>')
        for before, after in ((0, 0), (240, 0), (0, 240), (240, 240), (120, 360), (360, 120), (0, 0)))
    yield 'before-after', package(body)
    styles = ('<w:style w:type="paragraph" w:styleId="Tight"><w:name w:val="Tight"/><w:basedOn w:val="Normal"/>'
              '<w:pPr><w:spacing w:before="240" w:after="240"/><w:contextualSpacing/></w:pPr></w:style>'
              '<w:style w:type="paragraph" w:styleId="Loose"><w:name w:val="Loose"/><w:basedOn w:val="Normal"/>'
              '<w:pPr><w:spacing w:before="240" w:after="240"/></w:pPr></w:style>')
    order = ('Tight', 'Tight', 'Loose', 'Tight', 'Tight', 'Tight', 'Loose', 'Loose', 'Tight')
    body = ''.join(para(f'{style} {index} ' + words(8, index), f'<w:pStyle w:val="{style}"/>')
                   for index, style in enumerate(order))
    yield 'contextual', package(body, styles=styles)
    body = ''.join(
        para(f'Auto {index} ' + words(10, index), f'<w:spacing w:before="{before}" w:beforeAutospacing="{b}" '
             f'w:after="{after}" w:afterAutospacing="{a}"/>')
        for index, (before, b, after, a) in enumerate(
            ((0, 1, 0, 1), (0, 1, 0, 1), (400, 1, 400, 0), (400, 0, 400, 1), (0, 0, 0, 0), (0, 1, 0, 1))))
    yield 'autospacing', package(body)


def style_cases():
    styles = ('<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/>'
              '<w:next w:val="Normal"/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="480" w:after="120"/>'
              '<w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:b/>'
              '<w:sz w:val="32"/></w:rPr></w:style>'
              '<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Heading1"/>'
              '<w:next w:val="Normal"/><w:pPr><w:spacing w:before="240" w:after="60"/><w:ind w:left="360"/>'
              '<w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:i/><w:sz w:val="26"/></w:rPr></w:style>'
              '<w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body Text"/><w:basedOn w:val="Normal"/>'
              '<w:pPr><w:spacing w:after="120" w:line="276" w:lineRule="auto"/><w:ind w:firstLine="360"/>'
              '<w:jc w:val="both"/></w:pPr></w:style>'
              '<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Body"/>'
              '<w:pPr><w:ind w:left="720" w:right="720" w:firstLine="0"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>'
              '<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr>'
              '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:b/></w:rPr></w:style>')

    def styled(style, text):
        return para(text, f'<w:pStyle w:val="{style}"/>')

    body = (styled('Heading1', 'First heading') + styled('Body', words(70)) + styled('Heading2', 'Second level heading')
            + styled('Body', run(words(20)) + run(' strong words ', '<w:rStyle w:val="Strong"/>') + run(words(30, 3)))
            + styled('Quote', words(50, 5)) + styled('Heading2', 'Another second level heading that is long enough to wrap onto a second line of the page')
            + styled('Body', words(60, 7)))
    yield 'heading-body', package(body, styles=styles)
    filler = ''.join(styled('Body', words(70, index)) for index in range(7))
    for extra in (0, 1, 2):
        body = filler + lines(extra) + styled('Heading1', 'Heading near the page end') + styled('Body', words(90, 9))
        yield f'heading-page-end-{extra}', package(body, styles=styles)
    body = (styled('Heading1', 'Direct overrides') + para(run(words(40)), '<w:pStyle w:val="Body"/><w:ind w:firstLine="0"/><w:jc w:val="left"/>')
            + para(run(words(40), '<w:b w:val="0"/><w:sz w:val="20"/>'), '<w:pStyle w:val="Heading2"/>')
            + para(run(words(40)), '<w:pStyle w:val="Quote"/><w:spacing w:line="240" w:lineRule="auto"/>'))
    yield 'direct-overrides', package(body, styles=styles)


def header_footer_cases():
    tab = '<w:r><w:tab/></w:r>'
    stops = '<w:tabs><w:tab w:val="center" w:pos="4680"/><w:tab w:val="right" w:pos="9360"/></w:tabs>'

    def story(label):
        return para(run(f'{label} left') + tab + run('centre') + tab + run('Page ') + field('PAGE'), stops)

    stories = {'header1': ('header', story('Odd header')), 'header2': ('header', story('Even header')),
               'footer1': ('footer', story('Odd footer')), 'footer2': ('footer', story('Even footer'))}
    refs = (reference('header', 'header1') + reference('header', 'header2', 'even')
            + reference('footer', 'footer1') + reference('footer', 'footer2', 'even'))
    yield 'odd-even', package(lines(120), section(references=refs), stories=stories,
                              settings='<w:defaultTabStop w:val="720"/><w:evenAndOddHeaders/>')
    yield 'even-ignored', package(lines(120), section(references=refs), stories=stories)
    first = {'header1': ('header', story('Header')), 'footer1': ('footer', story('Footer'))}
    refs = reference('header', 'header1') + reference('footer', 'footer1')
    yield 'first-page-empty', package(lines(100), section('<w:titlePg/>', references=refs), stories=first)
    table = ('<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4680"/>'
             '<w:gridCol w:w="4680"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr>'
             + para('Header cell one') + '</w:tc><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr>'
             + para(run('Page ') + field('PAGE'), '<w:jc w:val="right"/>') + '</w:tc></w:tr></w:tbl>' + para(''))
    yield 'header-table', package(lines(60), section(references=reference('header', 'header1')),
                                  stories={'header1': ('header', table)})
    big = para(run('Large header', '<w:sz w:val="72"/>')) + para(run('Second header line'))
    yield 'header-large-font', package(lines(60), section(references=reference('header', 'header1')),
                                       stories={'header1': ('header', big)})
    wide = '<w:pgMar w:top="1440" w:right="2880" w:bottom="1440" w:left="720" w:header="720" w:footer="720" w:gutter="0"/>'
    body = lines(5, 'First') + section_break(references=refs) + lines(5, 'Second')
    yield 'linked-different-margins', package(body, section(margins=wide), stories=first)
    spaced = para('Header with space after', '<w:spacing w:after="600"/>')
    foot = para('Footer with space before', '<w:spacing w:before="600"/>')
    yield 'story-spacing', package(lines(60), section(references=refs),
                                   stories={'header1': ('header', spaced), 'footer1': ('footer', foot)})


def footnote_cases():
    def note(kind, index, text, mark=True):
        tag = kind[:-1]
        ref = f'<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{tag}Ref/></w:r>' if mark else ''
        return f'<w:{tag} w:id="{index}">{para(ref + run(" " + text))}</w:{tag}>'

    def ref(kind, index, custom=''):
        tag = kind[:-1]
        attribute = ' w:customMarkFollows="1"' if custom else ''
        return (f'<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{tag}Reference{attribute} w:id="{index}"/>'
                f'{"<w:t>" + custom + "</w:t>" if custom else ""}</w:r>')

    def body(kind, count=6, spread=12):
        return ''.join(para(run(f'Paragraph {index} ' + words(30, index)) + ref(kind, index + 2)
                            + run(' ' + words(spread, index + 3)))
                       for index in range(count))

    def notes(kind, count=6, length=10):
        return {kind: ''.join(note(kind, index + 2, f'Note {index} ' + words(length, index)) for index in range(count))}

    yield 'basic', package(body('footnotes'), notes=notes('footnotes'))
    yield 'long-notes', package(body('footnotes') + lines(20), notes=notes('footnotes', length=70))
    yield 'two-pages', package(body('footnotes', 14, 40), notes=notes('footnotes', 14, 16))
    for name, properties in (
        ('roman', '<w:numFmt w:val="lowerRoman"/>'),
        ('symbols', '<w:numFmt w:val="chicago"/>'),
        ('start-5', '<w:numStart w:val="5"/>'),
        ('restart-page', '<w:numRestart w:val="eachPage"/>'),
        ('beneath-text', '<w:pos w:val="beneathText"/>'),
    ):
        yield name, package(body('footnotes', 14, 40), section(notes=f'<w:footnotePr>{properties}</w:footnotePr>'),
                            notes=notes('footnotes', 14, 16))
    yield 'endnotes', package(body('endnotes'), notes=notes('endnotes'))
    yield 'endnotes-decimal', package(body('endnotes'), section(notes='<w:endnotePr><w:numFmt w:val="decimal"/></w:endnotePr>'),
                                      notes=notes('endnotes'))
    custom = (para(run('Custom mark ' + words(20)) + ref('footnotes', 2, '*') + run(' ' + words(10, 2)))
              + para(run('Automatic mark ' + words(20, 4)) + ref('footnotes', 3)))
    starred = para(run('*', '<w:vertAlign w:val="superscript"/>') + run(' Custom note'))
    marks = {'footnotes': f'<w:footnote w:id="2">{starred}</w:footnote>' + note('footnotes', 3, 'Automatic note')}
    yield 'custom-mark', package(custom, notes=marks)


def table_pagination_cases():
    def cell(content, width):
        return f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>{content}</w:tc>'

    def row(index, properties='', length=6):
        properties = f'<w:trPr>{properties}</w:trPr>' if properties else ''
        return (f'<w:tr>{properties}{cell(para(f"Row {index:02d}"), 2340)}'
                f'{cell(para(words(length, index)), 7020)}</w:tr>')

    def table(rows):
        borders = ''.join(f'<w:{side} w:val="single" w:sz="4" w:space="0" w:color="000000"/>'
                          for side in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'))
        return (f'<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/><w:tblBorders>{borders}</w:tblBorders>'
                '<w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2340"/><w:gridCol w:w="7020"/>'
                f'</w:tblGrid>{rows}</w:tbl>')

    plain = ''.join(row(index) for index in range(1, 61))
    yield 'plain', package(lines(3) + table(plain) + para('After table'))
    header = row(0, '<w:tblHeader/>') + ''.join(row(index) for index in range(1, 61))
    yield 'header-row', package(lines(3) + table(header) + para('After table'))
    two = row(0, '<w:tblHeader/>') + row(0, '<w:tblHeader/>') + ''.join(row(index) for index in range(1, 61))
    yield 'two-header-rows', package(lines(3) + table(two) + para('After table'))
    tall = ''.join(row(index, length=60) for index in range(1, 16))
    yield 'tall-rows-split', package(lines(3) + table(tall) + para('After table'))
    kept = ''.join(row(index, '<w:cantSplit/>', 60) for index in range(1, 16))
    yield 'tall-rows-cant-split', package(lines(3) + table(kept) + para('After table'))
    exact = ''.join(row(index, '<w:trHeight w:val="600" w:hRule="exact"/>') for index in range(1, 41))
    yield 'exact-rows', package(lines(3) + table(exact) + para('After table'))
    least = ''.join(row(index, '<w:trHeight w:val="600" w:hRule="atLeast"/>') for index in range(1, 41))
    yield 'at-least-rows', package(lines(3) + table(least) + para('After table'))
    for fit in (0, 1, 2):
        body = lines(42 + fit) + para('Kept with table', '<w:keepNext/>') + table(''.join(row(i) for i in range(1, 6)))
        yield f'keep-next-table-{fit}', package(body + para('After table'))


def break_text_cases():
    text = words(26)
    body = (para(run(text) + '<w:r><w:br/></w:r>' + run(words(26, 3)), '<w:jc w:val="both"/>')
            + para(run(text) + '<w:r><w:cr/></w:r>' + run(words(8, 3)))
            + para(run('Tab then break') + '<w:r><w:tab/><w:br/></w:r>' + run('next line'))
            + para('<w:r><w:br/></w:r>' + run('Starts after a break'))
            + para(run('Ends with a break') + '<w:r><w:br/></w:r>')
            + para(run('Clear all') + '<w:r><w:br w:type="textWrapping" w:clear="all"/></w:r>' + run('after clear')))
    yield 'line-breaks', package(body)
    yield 'line-breaks-compat14', {**package(body), 'word/settings.xml': package(body)['word/settings.xml'].replace('w:val="15"', 'w:val="14"')}
    soft = ' '.join(f'extra\u00adordinary{index}\u00adsyllable\u00adbreaking' for index in range(14))
    hard = ' '.join(f'non\u2011breaking\u2011hyphen{index}' for index in range(18))
    plain = ' '.join(f'ordinary-hyphen-chain-{index}' for index in range(18))
    body = (para(soft) + para(hard) + para(plain)
            + para(run('Element hyphens ') + ''.join(run(f'part{index}') + '<w:r><w:noBreakHyphen/></w:r>' for index in range(30)))
            + para(run('Soft elements ') + ''.join(run(f'part{index}') + '<w:r><w:softHyphen/></w:r>' for index in range(30))))
    yield 'hyphens', package(body)
    spaces = (para(' '.join(f'word{index}\u00a0glued{index}' for index in range(16)))
              + para('\u2003'.join(f'em{index}' for index in range(40)))
              + para('\u2002'.join(f'en{index}' for index in range(40)))
              + para('\u200b'.join(f'zero{index}' for index in range(40)))
              + para(run('Trailing spaces ' + words(11) + ' ' * 40 + 'after many spaces'))
              + para(run(' ' * 12 + 'Leading spaces ' + words(20)))
              + para(run('Double  spaces  between  words  ' * 6), '<w:jc w:val="both"/>'))
    yield 'spaces', package(spaces)
    long = (para('Supercalifragilisticexpialidocious' * 4) + para('https://example.com/' + '/'.join(WORDS * 2))
            + para('path\\' + '\\'.join(WORDS * 2)) + para('1234567890' * 12) + para('a,b;c:d.e!f?g' * 10)
            + para(run('Short lead ') + run('X' * 120)))
    yield 'unbreakable', package(long)
    narrow = MARGINS.replace('w:right="1440"', 'w:right="6480"')
    yield 'unbreakable-narrow', package(long, section(margins=narrow))
    punctuation = (para('"Quoted" (parenthesised) [bracketed] {braced} \u2014 dash \u2013 en \u2026 ellipsis ' * 4)
                   + para("it's o'clock 'single' \u201ccurly\u201d \u2018curly\u2019 " * 6)
                   + para('100% $5.00 #7 @home &c. A/B C+D E=F G<H I>J ' * 5))
    yield 'punctuation', package(punctuation)


def indent_cases():
    text = words(60)
    body = ''.join(para(text, f'<w:ind {indent}/>') for indent in (
        'w:left="720"', 'w:right="2880"', 'w:left="720" w:firstLine="720"', 'w:left="1440" w:hanging="720"',
        'w:left="-720"', 'w:left="720" w:right="-720"',
        'w:left="4000" w:right="4000"', 'w:start="720" w:end="720"', 'w:left="720" w:hanging="2000"'))
    yield 'variants', package(body)
    for align in ('center', 'right', 'both', 'distribute'):
        aligned = ''.join(para(text, f'<w:ind {indent}/><w:jc w:val="{align}"/>') for indent in (
            'w:left="720" w:firstLine="720"', 'w:left="1440" w:hanging="720"', 'w:left="720" w:right="1440"'))
        yield f'aligned-{align}', package(aligned)
    mirrored = ''.join(para(f'Mirrored {index} ' + words(40, index), '<w:ind w:left="1440" w:right="360"/><w:mirrorIndents/>')
                       for index in range(24))
    yield 'mirror-indents', package(mirrored)
    yield 'mirror-indents-margins', package(mirrored, settings='<w:mirrorMargins/><w:defaultTabStop w:val="720"/>')
    yield 'columns', package(''.join(para(words(30, index), '<w:ind w:left="360" w:hanging="360"/>') for index in range(20)),
                             section('<w:cols w:num="2" w:space="720"/>'))


COHORTS = {
    'feature-print-page-field-spaces': ('print-page-field-spaces-', print_page_field_spaces_cases),
    'feature-print-tab-successor': ('print-tab-successor-', print_tab_successor_cases),
    'feature-print-list-suffix': ('print-list-suffix-', print_list_suffix_cases),
    'feature-print-eq-enclosure': ('print-eq-enclosure-', print_eq_enclosure_cases),
    'feature-print-link-gaps': ('print-link-gaps-', print_link_gaps_cases),
    'feature-print-cell-records': ('print-cell-records-', print_cell_records_cases),
    'feature-print-grid-indent': ('print-grid-indent-', print_grid_indent_cases),
    'feature-print-legacy-grid': ('print-legacy-grid-', print_legacy_grid_cases),
    'feature-print-asymmetric-rule': ('print-asymmetric-rule-', print_asymmetric_rule_cases),
    'feature-print-punctuation-language': ('print-punctuation-language-', print_punctuation_language_cases),
    'feature-print-cell-rule': ('print-cell-rule-', print_cell_rule_cases),
    'feature-print-nested-order': ('print-nested-order-', print_nested_order_cases),
    'feature-print-nested-alignment': ('print-nested-alignment-', print_nested_alignment_cases),
    'feature-print-box-inset': ('print-box-inset-', print_box_inset_cases),
    'feature-print-piece-mark': ('print-piece-mark-', print_piece_mark_cases),
    'feature-print-piece-highlight': ('print-piece-highlight-', print_piece_highlight_cases),
    'feature-print-kern-after-comma': ('print-kern-after-comma-', print_kern_after_comma_cases),
    'feature-print-border-sides': ('print-border-sides-', print_border_sides_cases),
    'feature-print-border-spacing': ('print-border-spacing-', print_border_spacing_cases),
    'feature-print-exact-border': ('print-exact-border-', print_exact_border_cases),
    'feature-print-space-before-stop': ('print-space-before-stop-', print_space_before_stop_cases),
    'feature-print-piece-section': ('print-piece-section-', print_piece_section_cases),
    'feature-print-piece-controls': ('print-piece-controls-', print_piece_controls_cases),
    'feature-print-piece-object': ('print-piece-object-', print_piece_object_cases),
    'feature-print-piece-prefix': ('print-piece-prefix-', print_piece_prefix_cases),
    'feature-print-piece-format': ('print-piece-format-', print_piece_format_cases),
    'feature-print-body-piece': ('print-body-piece-', print_body_piece_cases),
    'feature-print-inner-priority': ('print-inner-priority-', print_inner_priority_cases),
    'feature-print-opening-priority': ('print-opening-priority-', print_opening_priority_cases),
    'feature-print-wrap-inside': ('print-wrap-inside-', print_wrap_inside_cases),
    'feature-print-wrap-outside': ('print-wrap-outside-', print_wrap_outside_cases),
    'feature-print-wrap-vertical': ('print-wrap-vertical-', print_wrap_vertical_cases),
    'feature-print-expanded-stop': ('print-expanded-stop-', print_expanded_stop_cases),
    'feature-print-scaled-boundary': ('print-scaled-boundary-', print_scaled_boundary_cases),
    'feature-print-fixed-scale': ('print-fixed-scale-', print_fixed_scale_cases),
    'feature-print-after-table': ('print-after-table-', print_after_table_cases),
    'feature-print-cell-inset': ('print-cell-inset-', print_cell_inset_cases),
    'feature-print-cell-vertical': ('print-cell-vertical-', print_cell_vertical_cases),
    'feature-print-gothic-spacing': ('print-gothic-spacing-', print_gothic_spacing_cases),
    'feature-print-cell-punctuation': ('print-cell-punctuation-', print_cell_punctuation_cases),
    'feature-print-kinsoku-ending': ('print-kinsoku-ending-', print_kinsoku_ending_cases),
    'feature-print-terminal-bracket': ('print-terminal-bracket-', print_terminal_bracket_cases),
    'feature-print-moved-tab': ('print-moved-tab-', print_moved_tab_cases),
    'feature-print-vertical-anchor': ('print-vertical-anchor-', print_vertical_anchor_cases),
    'feature-print-automatic-before': ('print-automatic-before-', automatic_before_print_cases),
    'feature-print-hanging-space': ('print-hanging-space-', hanging_space_print_cases),
    'feature-print-hanging-mark': ('print-hanging-mark-', hanging_mark_print_cases),
    'feature-print-japanese-symbol': ('print-japanese-symbol-', japanese_symbol_spacing_cases),
    'feature-print-table-mark': ('print-table-mark-', blank_table_marker_cases),
    'feature-print-hidden-row': ('print-hidden-row-', hidden_row_cases),
    'feature-print-sheet-orientation': ('print-sheet-orientation-', sheet_orientation_cases),
    'feature-print-aligned-edge': ('print-aligned-edge-', aligned_edge_cases),
    'feature-print-web-margin': ('print-web-margin-', web_margin_cases),
    'feature-print-break-bookmark': ('print-break-bookmark-', bookmark_target_cases),
    'feature-print-form-size': ('print-form-size-', square_print_cases),
    'feature-print-table-section': ('print-table-section-', table_title_story_cases),
    'feature-print-inherited-indent': ('print-inherited-indent-', hanging_inherited_cases),
    'feature-print-margin-tab': ('print-margin-tab-', tab_near_margin_cases),
    'feature-print-join-footer': ('print-join-footer-', print_join_footer_cases),
    'feature-print-wave-dash': ('print-wave-dash-', print_wave_dash_cases),
    'feature-print-centered-record': ('print-centered-record-', print_centered_record_cases),
    'feature-print-hyphen-space': ('print-hyphen-space-', print_hyphen_space_cases),
    'feature-print-anchor-record': ('print-anchor-record-', print_anchor_record_cases),
    'feature-print-tab-reflow': ('print-tab-reflow-', print_tab_reflow_cases),
    'feature-print-cell-decimal': ('print-cell-decimal-', print_cell_decimal_cases),
    'feature-print-edit-session': ('print-edit-session-', space_revision_cases),
    'feature-print-record-boundary': ('print-record-boundary-', print_record_boundary_cases),
    'feature-shared-cell-padding': ('shared-cell-padding-', asymmetric_horizontal_rule_cases),
    'feature-shared-cell-rule': ('shared-cell-rule-', shared_horizontal_rule_cases),
    'feature-hyphen-dictionary': ('hyphen-dictionary-', print_english_breakpoint_cases),
    'feature-print-buffer': ('print-buffer-', windows_printer_text_buffer_cases),
    'feature-drawing-beside-table': ('drawing-beside-table-', drawing_beside_offset_table_cases),
    'feature-print-anchor-before': ('print-anchor-before-', print_anchor_before_cases),
    'feature-print-edge-space': ('print-edge-space-', print_mixed_edge_spaces_cases),
    'feature-print-alternate-kern': ('print-alternate-kern-', print_latin_alternate_device_cases),
    'feature-print-kern-source': ('print-kern-source-', print_kerning_source_cases),
    'feature-print-device-kern': ('print-device-kern-', print_latin_device_kern_cases),
    'feature-symbol-row-height': ('symbol-row-height-', print_symbol_row_height_cases),
    'feature-tab-leader-weight': ('tab-leader-weight-', print_leader_weight_cases),
    'feature-number-label-space': ('number-label-space-', print_number_label_spacing_cases),
    'feature-center-tab-tail': ('center-tab-tail-', print_center_tab_trailing_space_cases),
    'feature-repeated-negative-tab': ('repeated-negative-tab-', successive_negative_indent_tab_cases),
    'feature-negative-tab': ('negative-tab-', negative_indent_tab_cases),
    'feature-floating-text-distance': ('floating-text-distance-', floating_text_distance_cases),
    'feature-floating-stacked-text': ('floating-stacked-text-', floating_stacked_text_cases),
    'feature-balanced-numeric-wrap': ('balanced-numeric-wrap-', print_balanced_numeric_wrap_cases),
    'feature-balanced-numeric-stop': ('balanced-numeric-stop-', print_balanced_numeric_stop_cases),
    'feature-floating-facing-edge': ('floating-facing-edge-', floating_facing_edge_cases),
    'feature-floating-dual-vertical': ('floating-dual-vertical-', floating_dual_vertical_cases),
    'feature-floating-vertical-values': ('floating-vertical-values-', floating_vertical_values_cases),
    'feature-mixed-opentype': ('mixed-opentype-', print_mixed_opentype_cases),
    'feature-mixed-symbol': ('mixed-symbol-', print_mixed_symbol_cases),
    'feature-floating-signed-x': ('floating-signed-x-', floating_signed_offset_cases),
    'feature-floating-margin-parity': ('floating-margin-parity-', floating_facing_margin_cases),
    'feature-floating-signed-y': ('floating-signed-y-', floating_signed_vertical_cases),
    'feature-floating-offset': ('floating-offset-', floating_offset_cases),
    'feature-floating-origin': ('floating-origin-', floating_origin_cases),
    'feature-floating-x-codes': ('floating-x-codes-', floating_sentinel_cases),
    'feature-floating-outer-edge': ('floating-outer-edge-', floating_outer_edge_cases),
    'feature-floating-column-anchor': ('floating-column-anchor-', floating_column_anchor_cases),
    'feature-floating-default-anchor': ('floating-default-anchor-', floating_default_anchor_cases),
    'feature-print-nested-indent': ('print-nested-indent-', print_nested_indent_cases),
    'feature-print-parent-autofit': ('print-parent-autofit-', print_parent_autofit_cases),
    'feature-print-nested-width': ('print-nested-width-', print_nested_width_cases),
    'feature-print-half-cell-stop': ('print-half-cell-stop-', print_half_cell_stop_cases),
    'feature-print-page-records': ('print-page-records-', print_page_record_cases),
    'feature-print-nested-merge': ('print-nested-merge-', print_nested_merge_cases),
    'feature-print-proportional-japanese': ('print-proportional-japanese-', print_proportional_japanese_cases),
    'feature-print-mixed-word-wrap': ('print-mixed-word-wrap-', print_mixed_word_wrap_cases),
    'feature-print-word-break': ('print-word-break-', print_word_break_cases),
    'feature-print-script-records': ('print-script-records-', print_script_record_cases),
    'feature-print-synthetic-century': ('print-synthetic-century-', print_synthetic_century_cases),
    'feature-print-font-rounding': ('print-font-rounding-', printer_font_rounding_cases),
    'feature-print-wrapped-records': ('print-wrapped-records-', print_wrapped_record_cases),
    'feature-print-font-spacing': ('print-font-spacing-', gap_float_cases),
    'feature-print-char-indents': ('print-char-indents-', print_char_indent_cases),
    'feature-print-printer-tie': ('print-printer-tie-', printer_tie_cases),
    'feature-print-boundary-step': ('print-boundary-step-', print_boundary_step_cases),
    'feature-print-balanced-tracking': ('print-balanced-tracking-', balanced_tracking_cases),
    'feature-print-mixed-spaces': ('print-mixed-spaces-', print_mixed_spaces_cases),
    'feature-print-cell-tracking': ('print-cell-tracking-', print_cell_tracking_cases),
    'feature-print-line-end': ('print-line-end-', print_line_end_cases),
    'feature-print-tracking-edge': ('print-tracking-edge-', print_tracking_edge_cases),
    'feature-print-table-spread': ('print-table-spread-', print_table_spread_cases),
    'feature-print-rule-width': ('print-rule-width-', print_rule_width_cases),
    'feature-print-split-rule': ('print-split-rule-', print_split_rule_cases),
    'feature-print-table-frame': ('print-table-frame-', print_table_frame_cases),
    'feature-print-table-origin': ('print-table-origin-', print_table_origin_cases),
    'feature-print-blank-page-fit': ('print-blank-page-fit-', print_blank_page_fit_cases),
    'feature-print-inline-raster-gap': ('print-inline-raster-gap-', print_inline_raster_gap_cases),
    'feature-print-inline-object-gap': ('print-inline-object-gap-', print_inline_object_gap_cases),
    'feature-print-tab-punctuation': ('print-tab-punctuation-', print_tab_punctuation_cases),
    'feature-print-ideographic-fit': ('print-ideographic-fit-', print_ideographic_fit_cases),
    'feature-print-japanese-space-fit': ('print-japanese-space-fit-', print_japanese_space_fit_cases),
    'feature-print-manual-label': ('print-manual-label-', print_manual_label_cases),
    'feature-print-near-margin': ('print-near-margin-', print_near_margin_cases),
    'feature-print-punctuation-break': ('print-punctuation-break-', print_punctuation_break_cases),
    'feature-print-mixed-exact': ('print-mixed-exact-', print_mixed_exact_cases),
    'feature-print-exact-after': ('print-exact-after-', print_exact_after_cases),
    'feature-print-counter-style': ('print-counter-style-', print_counter_style_cases),
    'feature-print-first-line-chars': ('print-first-line-chars-', print_first_line_chars_cases),
    'feature-print-grid-cells': ('print-grid-cells-', print_grid_cell_cases),
    'feature-print-empty-list': ('print-empty-list-', print_empty_list_cases),
    'feature-print-grid-leading-blanks': ('print-grid-leading-blanks-', print_grid_cell_blank_cases),
    'feature-print-western-tab': ('print-western-tab-', print_western_tab_cases),
    'feature-print-list-suffix-spacing': ('print-list-suffix-spacing-', print_list_suffix_tracking_cases),
    'feature-print-bold-auto-gap': ('print-bold-auto-gap-', print_bold_auto_gap_cases),
    'feature-print-bold-space': ('print-bold-space-', print_bold_space_cases),
    'feature-print-multiple-space': ('print-multiple-space-', print_multiple_space_cases),
    'feature-print-literal-number': ('print-literal-number-', print_literal_number_cases),
    'feature-print-list-label-face': ('print-list-label-face-', print_list_label_face_cases),
    'feature-print-bold-balanced-space': ('print-bold-balanced-space-', print_balanced_space_cases),
    'feature-print-missing-font': ('print-missing-font-', print_missing_font_cases),
    'feature-print-font-list': ('print-font-list-', print_font_list_cases),
    'feature-print-justified-japanese': ('print-justified-japanese-', print_justified_japanese_cases),
    'feature-print-cell-group': ('print-cell-group-', print_cell_group_cases),
    'feature-print-cell-inline': ('print-cell-inline-', print_cell_inline_cases),
    'feature-print-merge-border': ('print-merge-border-', print_merge_border_cases),
    'feature-print-row-pitch': ('print-row-pitch-', print_row_pitch_cases),
    'feature-print-merge-padding': ('print-merge-padding-', print_merge_padding_cases),
    'feature-print-merge-frame': ('print-merge-frame-', print_merge_frame_cases),
    'feature-print-merge-closing': ('print-merge-closing-', print_merge_closing_cases),
    'feature-print-merge-owner': ('print-merge-owner-', print_merge_owner_cases),
    'feature-print-toc-refresh': ('print-toc-refresh-', print_toc_refresh_cases),
    'feature-print-symbol-classes': ('print-symbol-classes-', print_symbol_classes),
    'feature-print-float-indent': ('print-float-indent-', print_float_indent_cases),
    'feature-print-symbol-grid': ('print-symbol-grid-', print_symbol_grid_cases),
    'feature-print-merge-table-rules': ('print-merge-table-rules-', print_merge_table_rule_cases),
    'feature-print-tab-words': ('print-tab-words-', print_tab_word_cases),
    'feature-print-tab-alignment': ('print-tab-alignment-', print_tab_alignment_cases),
    'feature-print-grid-device': ('print-grid-device-', grid_device_cases),
    'feature-print-grid-fine': ('print-grid-fine-', grid_fine_cases),
    'feature-print-auto-contraction': ('print-auto-contraction-', automatic_squeeze_cases),
    'feature-print-justify-grid': ('print-justify-grid-', fixed_justify_cases),
    'feature-print-balanced-grid': ('print-balanced-grid-', grid_natural_cases),
    'feature-print-number-contraction': ('print-number-contraction-', number_contraction_cases),
    'feature-print-minimum-leading': ('print-minimum-leading-', min_line_cases),
    'feature-print-minimum-cells': ('print-minimum-cells-', minimum_cell_baseline_cases),
    'feature-print-oversize': ('print-oversize-', oversized_sheet_cases),
    'feature-print-preceding-float': ('print-preceding-float-', preceding_float_cases),
    'feature-print-saved-grid': ('print-saved-grid-', saved_grid_cases),
    'feature-print-font-slots': ('print-font-slots-', hint_slot_cases),
    'feature-print-list-tracking': ('print-list-tracking-', numbered_tracking_cases),
    'feature-print-grid-number': ('print-grid-number-', numbered_grid_cases),
    'feature-print-ideographic-space': ('print-ideographic-space-', interior_space_cases),
    'feature-print-label-space': ('print-label-space-', first_number_cases),
    'feature-print-inline-dots': ('print-inline-dots-', inline_repeated_width_cases),
    'feature-print-inline-twips': ('print-inline-twips-', inline_dimension_cases),
    'feature-print-inline-tail': ('print-inline-tail-', inline_whitespace_cases),
    'feature-print-latin-cjk-fallback': ('print-latin-cjk-fallback-', latin_cjk_fallback_cases),
    'feature-print-font-source': ('print-font-source-', cjk_font_source_cases),
    'feature-print-numbered-start': ('print-numbered-start-', first_numbered_run_cases),
    'feature-print-overflow-spacing': ('print-overflow-spacing-', overflow_spacing_cases),
    'feature-print-inline-leading': ('print-inline-leading-', inline_leading_cases),
    'feature-print-hanging-spacing': ('print-hanging-spacing-', hanging_spacing_cases),
    'feature-print-grid-pairs': ('print-grid-pairs-', grid_punctuation_cases),
    'feature-print-field-spacing': ('print-field-spacing-', field_autospace_cases),
    'feature-print-balanced-numbers': ('print-balanced-numbers-', balanced_number_spacing_cases),
    'feature-print-line-fractions': ('print-line-fractions-', print_spacing_fraction_cases),
    'feature-print-forward-pageref': ('print-forward-pageref-', forward_page_reference_cases),
    'feature-print-inherited-spacing': ('print-inherited-spacing-', gap_option_cases),
    'feature-print-default-language': ('print-default-language-', language_spacing_cases),
    'feature-print-enclosed-characters': ('print-enclosed-characters-', enclosed_character_cases),
    'feature-print-cell-margins': ('print-cell-margins-', cell_rounding_cases),
    'feature-print-cell-alignment': ('print-cell-alignment-', cell_position_cases),
    'feature-print-table-hairlines': ('print-table-hairlines-', table_hairline_cases),
    'feature-print-space-after': ('print-space-after-', print_spacing_after_cases),
    'feature-print-numbered-spacing': ('print-numbered-spacing-', print_numbered_spacing_cases),
    'feature-print-kana-features': ('print-kana-features-', print_kana_feature_cases),
    'feature-print-uniform-width': ('print-uniform-width-', print_constant_width_cases),
    'feature-print-kana-kerning': ('print-kana-kerning-', print_kana_kerning_cases),
    'feature-print-spaces': ('print-spaces-', print_space_cases),
    'feature-print-run-changes': ('print-run-changes-', fragment_print_cases),
    'feature-print-indents': ('print-indents-', print_indent_cases),
    'feature-consecutive-page-marks': ('consecutive-page-marks-', consecutive_page_break_cases),
    'feature-paragraph-break-mark': ('paragraph-break-mark-', paragraph_page_break_mark_cases),
    'feature-table-break-mark': ('table-break-mark-', table_page_break_mark_cases),
    'feature-grid-break-fit': ('grid-break-fit-', paragraph_fit_break_cases),
    'feature-print-compressed-font': ('print-compressed-font-', compressed_face_cases),
    'feature-legacy-break-mark': ('legacy-break-mark-', legacy_page_break_mark_cases),
    'feature-explicit-row-minimum': ('explicit-row-minimum-', explicit_minimum_row_cases),
    'feature-print-spacing-rounding': ('print-spacing-rounding-', character_pitch_rounding_cases),
    'feature-print-character-pitch': ('print-character-pitch-', print_character_pitch_cases),
    'feature-drawing-below-table': ('drawing-below-table-', large_drawing_after_table_cases),
    'feature-drawing-right-of-table': ('drawing-right-of-table-', drawing_right_of_table_cases),
    'feature-drawing-left-of-table': ('drawing-left-of-table-', drawing_after_table_cases),
    'feature-floating-text-automatic': ('floating-text-automatic-', floating_text_automatic_cases),
    'feature-floating-text-split': ('floating-text-split-', floating_text_split_cases),
    'feature-print-alignment': ('print-alignment-', print_alignment_cases),
    'feature-table-row-minimum': ('table-row-minimum-', minimum_row_pagination_cases),
    'feature-floating-text-anchor': ('floating-text-anchor-', floating_text_anchor_cases),
    'feature-print-legacy-bold': ('print-legacy-bold-', legacy_bold_cases),
    'feature-grouped-wrap-overlap': ('grouped-wrap-overlap-', group_overlap_cases),
    'feature-tab-text-height': ('tab-text-height-', tab_line_height_cases),
    'feature-hanging-tab-cjk': ('hanging-tab-cjk-', character_hanging_tab_cases),
    'feature-grid-minimum': ('grid-minimum-', grid_minimum_cases),
    'feature-grid-break-runs': ('grid-break-runs-', grid_blank_line_cases),
    'feature-font-charset': ('font-charset-', script_substitute_cases),
    'feature-sheet-layout': ('sheet-layout-', sheet_page_cases),
    'feature-drawing-table-split': ('drawing-table-split-', table_foot_cases),
    'feature-drawing-above-table': ('drawing-above-table-', table_clearance_cases),
    'feature-print-multiple': ('print-multiple-', automatic_pitch_cases),
    'feature-print-baseline': ('print-baseline-', baseline_rounding_cases),
    'feature-short-grid-pitch': ('short-grid-pitch-', short_grid_pitch_cases),
    'feature-implicit-grid-pitch': ('implicit-grid-pitch-', implicit_grid_pitch_cases),
    'feature-print-descent': ('print-descent-', single_descent_cases),
    'feature-print-pitch': ('print-pitch-', print_pitch_cases),
    'feature-print-origin': ('print-origin-', print_origin_cases),
    'feature-cell-character-grid': ('cell-character-grid-', cell_character_grid_cases),
    'feature-halfwidth-kana': ('halfwidth-kana-', halfwidth_kana_cases),
    'feature-cjk-face': ('cjk-face-', cjk_face_cases),
    'feature-character-indent': ('character-indent-', character_indent_cases),
    'feature-arial-substitute': ('arial-substitute-', arial_substitute_cases),
    'feature-edge-tab': ('edge-tab-', edge_tab_cases),
    'feature-generated-label': ('generated-label-', generated_label_cases),
    'feature-substitute-font': ('substitute-font-', substitute_font_cases),
    'feature-balanced-number': ('balanced-number-', balanced_number_cases),
    'feature-story-frame': ('story-frame-', story_frame_cases),
    'feature-empty-grid': ('empty-grid-', empty_grid_cases),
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
    'feature-doc-grid': ('grid-', doc_grid_cases),
    'feature-line-spacing': ('line-spacing-', line_spacing_cases),
    'feature-styles': ('style-', style_cases),
    'feature-header-footer': ('header-footer-', header_footer_cases),
    'feature-footnotes': ('note-', footnote_cases),
    'feature-table-pagination': ('table-', table_pagination_cases),
    'feature-break-text': ('text-', break_text_cases),
    'feature-indents': ('indent-', indent_cases),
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
            # ZipFile encodes XML strings as UTF-8 and preserves image bytes.
            archive.writestr(info, data)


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
