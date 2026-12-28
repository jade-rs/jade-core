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
                    yield f'{key}-{rule}-{widths[0]}-{pad}', package(body)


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
