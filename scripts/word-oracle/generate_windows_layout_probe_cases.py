"""Build the deterministic Windows Word layout probes of round 116.

Each cohort is a set of stepped documents that isolates one layout rule.
`ORIGINAL` maps every fixture name to the folder and file stem under which
the document was first captured, so a capture can be matched to its fixture.
"""
import argparse
import re
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from generate_windows_layout_document_cases import (
    business_document_cases, floating_table_cases, japanese_text_cases, nested_table_cases, page_table_cases,
    section_cases, style_cases)
from generate_windows_layout_feature_cases import (
    CONTENT, PREFIX, R, REL, ROOT, W, field, lines, package, para, reference, run, section, section_break, words)
from generate_windows_layout_feature_cases import write as write_parts
from generate_windows_layout_wave6_cases import (
    autofit_table_cases, compatibility_cases, content_control_cases, field_result_cases, latin_line_break_cases,
    note_layout_cases, office_document_cases, tracked_change_cases)

BR = '<w:r><w:br w:type="page"/></w:r>'
CB = '<w:r><w:br w:type="column"/></w:r>'
LINE_BREAK = '<w:r><w:br/></w:r>'
TAB = '<w:r><w:tab/></w:r>'
BOTH = '<w:jc w:val="both"/>'
CENTER, RIGHT = '<w:jc w:val="center"/>', '<w:jc w:val="right"/>'
CONTINUOUS = '<w:type w:val="continuous"/>'
NEXT_PAGE = '<w:type w:val="nextPage"/>'
NEXT_COLUMN = '<w:type w:val="nextColumn"/>'
TWO = '<w:cols w:num="2" w:space="720"/>'
THREE = '<w:cols w:num="3" w:space="720"/>'
ARIAL = '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>'
COURIER = '<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
SUPERSCRIPT = '<w:vertAlign w:val="superscript"/>'
SUP = f'<w:rPr>{SUPERSCRIPT}</w:rPr>'
NO_WIDOW = '<w:widowControl w:val="0"/>'
TABLE = ('<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>'
         '<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>')
ONE_LINE_TABLE = TABLE.replace('<w:tr>', '<w:tr><w:trPr><w:trHeight w:val="276" w:hRule="exact"/></w:trPr>')

# Advance widths of the space and of `a` to `z` in units of 2048 per em, as
# the Windows fonts state them. The probes that step an indent across the
# point where one more word fits derive their widths from these.
LETTERS = ' abcdefghijklmnopqrstuvwxyz'
ADVANCES = {
    'times': (512, 909, 1024, 909, 1024, 909, 682, 1024, 1024, 569, 569, 1024, 569, 1593, 1024, 1024, 1024, 1024,
              682, 797, 569, 1024, 1024, 1479, 1024, 1024, 909),
    'arial': (569, 1139, 1139, 1024, 1139, 1139, 569, 1139, 1139, 455, 455, 1024, 455, 1706, 1139, 1139, 1139, 1139,
              682, 1024, 569, 1139, 1024, 1479, 1024, 1024, 1024),
    'courier': (1229,) * 27,
}


def measure(face, size):
    """Return a function giving the width of a text in points."""
    advances = dict(zip(LETTERS, ADVANCES[face]))
    return lambda text: sum(advances[character] for character in text) * size / 2048


def compat(parts, mode):
    parts = dict(parts)
    parts['word/settings.xml'] = parts['word/settings.xml'].replace('w:val="15"', f'w:val="{mode}"')
    return parts


def margins(**changes):
    values = dict(top=1440, right=1440, bottom=1440, left=1440, header=720, footer=720, gutter=0)
    values.update(changes)
    return '<w:pgMar ' + ' '.join(f'w:{key}="{value}"' for key, value in values.items()) + '/>'


def tabs(*stops):
    """Tab stops from (kind, position) or (kind, position, leader)."""
    return '<w:tabs>' + ''.join(
        f'<w:tab w:val="{kind}"' + ''.join(f' w:leader="{leader}"' for leader in leaders) + f' w:pos="{position}"/>'
        for kind, position, *leaders in stops) + '</w:tabs>'


def line_spacing(line, rule):
    return f'<w:spacing w:line="{line}" w:lineRule="{rule}"/>'


def grid(kind, pitch, extra=''):
    return section(f'<w:docGrid w:type="{kind}" w:linePitch="{pitch}"{extra}/>')


def auto_spaced(text, before=0, b=1, after=0, a=1, extra=''):
    return para(text, f'<w:spacing w:before="{before}" w:beforeAutospacing="{b}" w:after="{after}" w:afterAutospacing="{a}"/>' + extra)


def one_cell(content):
    return ('<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>'
            f'<w:tr><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr>{content}</w:tc></w:tr></w:tbl>')


# --- characters: hidden paragraph marks, small caps, raised text, scaling and tracking

HIDDEN_MARK = '<w:rPr><w:vanish/></w:rPr>'


def marked(content, properties='', hidden_mark=False):
    """A paragraph whose mark may be hidden; an empty text gives no run."""
    if not content.startswith('<'):
        content = run(content) if content else ''
    mark = HIDDEN_MARK if hidden_mark else ''
    properties = f'<w:pPr>{properties}{mark}</w:pPr>' if properties or mark else ''
    return f'<w:p>{properties}{content}</w:p>'


def hidden_paragraph(properties):
    return f'<w:p><w:pPr>{properties}{HIDDEN_MARK}</w:pPr>' + run('Entirely hidden paragraph.', '<w:vanish/>') + '</w:p>'


def fixed_table(*cells):
    row = ''.join(f'<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{cell}</w:tc>' for cell in cells)
    columns = ''.join('<w:gridCol w:w="3000"/>' for _ in cells)
    return ('<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblLayout w:type="fixed"/></w:tblPr>'
            f'<w:tblGrid>{columns}</w:tblGrid><w:tr>{row}</w:tr></w:tbl>')


def hidden_mark_cases():
    p, whole = marked, hidden_paragraph
    tail = para(words(40))
    continuous = section(CONTINUOUS)
    yield 'probe-hm-center-left', package(p('Centered first. ', CENTER, True) + p('Left second.') + tail)
    yield 'probe-hm-left-right', package(p('Left first. ', '', True) + p('Right second.', RIGHT) + tail)
    yield 'probe-hm-indent-spacing', package(
        para('Lead paragraph.')
        + p('First ' + words(12) + ' ', '<w:spacing w:before="240" w:after="120" w:line="480" w:lineRule="auto"/><w:ind w:left="720" w:firstLine="360"/>', True)
        + p('Second ' + words(20), '<w:spacing w:before="600" w:after="480"/><w:ind w:left="1440" w:hanging="360"/>')
        + tail)
    yield 'probe-hm-three', package(
        p('One centered. ', CENTER, True) + p('Two right. ', RIGHT + '<w:spacing w:before="300"/>', True)
        + p('Three left indented.', '<w:ind w:left="1000"/><w:spacing w:after="200"/>') + tail)
    yield 'probe-hm-before-table', package(
        para('Lead paragraph.') + p('Hidden mark before table. ', CENTER + '<w:spacing w:before="200" w:after="200"/>', True)
        + fixed_table(p('Cell one'), p('Cell two')) + tail)
    yield 'probe-hm-before-section', package(
        para('Lead paragraph.') + p('Hidden mark first. ', CENTER, True)
        + f'<w:p><w:pPr>{RIGHT}{continuous}</w:pPr>' + run('Section end paragraph.') + '</w:p>'
        + tail)
    yield 'probe-hm-on-section-para', package(
        para('Lead paragraph.')
        + f'<w:p><w:pPr>{CENTER}{HIDDEN_MARK}{continuous}</w:pPr>' + run('Section end hidden mark. ') + '</w:p>'
        + p('Next section right.', RIGHT) + tail)
    yield 'probe-hm-last-in-doc', package(para('Lead paragraph.') + p('Last paragraph hidden mark.', CENTER, True))
    spaced = '<w:spacing w:before="480" w:after="480"/>'
    yield 'probe-hm-empty', package(
        para('Lead paragraph.') + p('', spaced, True) + p('After empty hidden mark.', RIGHT) + tail)
    yield 'probe-hm-empty-run', package(
        para('Lead paragraph.') + p('', spaced, True) + p('', spaced, True) + p('After two empty hidden marks.', RIGHT) + tail)

    yield 'probe-hw-props', package(
        p('Before, centered.', CENTER) + whole(spaced + '<w:ind w:left="2000"/>')
        + p('After, right aligned.', RIGHT + '<w:spacing w:before="240"/>') + tail)
    yield 'probe-hw-first', package(whole(spaced) + p('After hidden first paragraph.', CENTER) + tail)
    yield 'probe-hw-before-table', package(
        para('Lead paragraph.') + whole(spaced) + fixed_table(p('Cell one'), p('Cell two')) + tail)
    yield 'probe-hw-two', package(
        para('Lead paragraph.') + whole(spaced) + whole(CENTER) + p('After two hidden paragraphs.', RIGHT) + tail)
    yield 'probe-hw-last', package(para('Lead paragraph.') + para('Second.') + whole(spaced))
    yield 'probe-hw-visible-mark', package(
        para('Lead paragraph.') + f'<w:p><w:pPr>{spaced}</w:pPr>'
        + run('Hidden text, visible mark.', '<w:vanish/>') + '</w:p>' + para('After.') + tail)
    yield 'probe-hm-in-cell', package(
        para('Lead paragraph.') + fixed_table(p('Cell hidden mark. ', CENTER, True) + p('joined in cell', RIGHT), p('Cell two'))
        + tail)
    yield 'probe-hm-cell-last', package(
        para('Lead paragraph.') + fixed_table(p('Only paragraph, hidden mark', CENTER, True), p('Cell two') + p('second line'))
        + tail)
    yield 'probe-hm-long-wrap', package(
        p(words(25) + ' ', '<w:jc w:val="both"/><w:ind w:left="720"/>', True) + p(words(25, 5), '<w:ind w:left="0" w:firstLine="720"/>') + tail)
    yield 'probe-hm-page-break-before', package(
        p('First. ', '', True) + p('Second has page break before.', '<w:pageBreakBefore/>') + tail)
    yield 'probe-hm-first-page-break-before', package(
        para('Lead paragraph.') + p('First has page break before. ', '<w:pageBreakBefore/>', True) + p('Second.') + tail)


def hidden_mark_property_cases():
    p = marked
    tail = para(words(40))
    lead = para('Lead paragraph.')
    first = '<w:spacing w:before="200" w:after="100" w:line="360" w:lineRule="auto"/><w:ind w:left="600" w:firstLine="300"/><w:jc w:val="center"/>'
    second = '<w:spacing w:before="500" w:after="300"/><w:ind w:left="1500" w:hanging="400"/><w:jc w:val="right"/>'
    yield 'probe-x1-long-long', package(lead + p(words(25) + ' ', first, True) + p(words(25, 5), second) + tail)
    yield 'probe-x1-short-long', package(lead + p('Short first. ', first, True) + p(words(25, 5), second) + tail)
    yield 'probe-x1-long-short', package(lead + p(words(25) + ' ', first, True) + p('short second.', second) + tail)
    middle = '<w:spacing w:before="700" w:after="60"/><w:ind w:left="2400" w:firstLine="200"/><w:jc w:val="left"/>'
    yield 'probe-x2-three-one-line', package(
        lead + p(words(14) + ' ', first, True) + p('mid. ', middle, True) + p(words(20, 5), second) + tail)
    near, far = tabs(('left', 3000)), tabs(('left', 5000))
    yield 'probe-x3-tabs', package(lead + p(run('A') + TAB + run('B '), near, True) + p(run('C') + TAB + run('D'), far) + tail)
    yield 'probe-x3-tabs-rev', package(lead + p(run('A') + TAB + run('B '), far, True) + p(run('C') + TAB + run('D'), near) + tail)
    numbering = ('<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>'
                 '<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/>'
                 '<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>'
                 '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
    item = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>'
    yield 'probe-x4-num-first', package(
        lead + p('Numbered first. ', item, True) + p('Plain second.') + p('Numbered third.', item) + tail, numbering=numbering)
    yield 'probe-x4-num-second', package(
        lead + p('Plain first. ', '', True) + p('Numbered second.', item) + p('Numbered third.', item) + tail, numbering=numbering)
    yield 'probe-x4-num-both', package(
        lead + p('Numbered first. ', item, True) + p('Numbered second.', item) + p('Numbered third.', item) + tail, numbering=numbering)
    exact = '<w:spacing w:line="600" w:lineRule="exact"/>'
    yield 'probe-x5-exact-first', package(lead + p(words(25) + ' ', exact, True) + p(words(25, 5)) + tail)
    yield 'probe-x5-exact-second', package(lead + p(words(25) + ' ', '', True) + p(words(25, 5), exact) + tail)
    yield 'probe-x6-spec-vanish', package(
        lead + f'<w:p><w:pPr>{CENTER}<w:rPr><w:vanish/><w:specVanish/></w:rPr></w:pPr>' + run('Style separator. ') + '</w:p>'
        + p('Right second.', RIGHT) + tail)
    yield 'probe-x6-spec-vanish-only', package(
        lead + f'<w:p><w:pPr>{CENTER}<w:rPr><w:specVanish/></w:rPr></w:pPr>' + run('Spec only. ') + '</w:p>'
        + p('Right second.', RIGHT) + tail)
    yield 'probe-x7-big-hidden-mark', package(
        lead + '<w:p><w:pPr><w:rPr><w:vanish/><w:sz w:val="72"/></w:rPr></w:pPr>' + run('Big hidden mark. ') + '</w:p>'
        + p('Second.') + tail)
    yield 'probe-x7-big-visible-mark', package(
        lead + p('First. ', '', True) + '<w:p><w:pPr><w:rPr><w:sz w:val="72"/></w:rPr></w:pPr>' + run('Second with big mark.') + '</w:p>'
        + tail)
    yield 'probe-x8-hidden-run-then-mark', package(
        lead + f'<w:p><w:pPr>{CENTER}{HIDDEN_MARK}</w:pPr>' + run('Visible ') + run('hidden tail', '<w:vanish/>') + '</w:p>'
        + p('Right second.', RIGHT) + tail)
    yield 'probe-x9-keep', package(
        lead + p('First spaced. ', '<w:spacing w:before="400" w:after="400"/>', True) + p('', '<w:spacing w:before="900" w:after="900"/>', True)
        + p('Third.', '<w:spacing w:before="100" w:after="100"/>') + tail)
    yield 'probe-x10-hidden-text-visible-mark-after', package(
        lead + p('First. ', '<w:spacing w:before="400"/>', True)
        + f'<w:p><w:pPr>{RIGHT}<w:spacing w:before="900" w:after="300"/></w:pPr>' + run('all hidden', '<w:vanish/>') + '</w:p>' + tail)
    yield 'probe-x11-borders', package(
        lead + p('Boxed first. ', '<w:pBdr><w:top w:val="single" w:sz="8" w:space="1" w:color="000000"/>'
                 '<w:bottom w:val="single" w:sz="8" w:space="1" w:color="000000"/></w:pBdr>', True)
        + p('Plain second.') + tail)


def hidden_mark_merge_cases():
    p = marked
    tail = para(words(40))
    lead = para('Lead paragraph.')

    def properties(before, after, line, left, first, align):
        indent = (f'<w:ind w:left="{left}" w:hanging="{-first}"/>' if first < 0
                  else f'<w:ind w:left="{left}" w:firstLine="{first}"/>')
        return f'<w:spacing w:before="{before}" w:after="{after}" w:line="{line}" w:lineRule="auto"/>{indent}<w:jc w:val="{align}"/>'

    def document(first, second, count=25):
        return package(lead + p(words(count) + ' ', first, True) + p(words(25, 5), second) + tail)

    pp = properties
    yield 'probe-y1', document(pp(140, 260, 360, 600, 300, 'left'), pp(460, 340, 240, 1500, -400, 'left'))
    yield 'probe-y2', document(pp(140, 260, 240, 600, 300, 'left'), pp(460, 340, 240, 1500, -400, 'left'))
    yield 'probe-y3', document(pp(140, 260, 240, 600, 300, 'both'), pp(460, 340, 240, 1500, -400, 'center'))
    yield 'probe-y4', document(pp(0, 0, 240, 0, 0, 'left'), pp(460, 0, 240, 0, 0, 'left'))
    yield 'probe-y5', document(pp(0, 260, 240, 0, 0, 'left'), pp(0, 0, 240, 0, 0, 'left'))
    yield 'probe-y6', document(pp(140, 0, 240, 0, 0, 'left'), pp(0, 0, 240, 0, 0, 'left'))
    yield 'probe-y7', document(pp(0, 0, 240, 0, 0, 'left'), pp(0, 340, 240, 0, 0, 'left'))
    yield 'probe-y8', document(pp(140, 260, 240, 600, 300, 'left'), pp(460, 340, 240, 1500, -400, 'left'), count=45)
    yield 'probe-y9', document(pp(0, 0, 360, 0, 0, 'left'), pp(0, 0, 240, 0, 0, 'left'))
    yield 'probe-y10', document(pp(0, 0, 240, 0, 0, 'left'), pp(0, 0, 360, 0, 0, 'left'))
    yield 'probe-y11', document(pp(0, 0, 240, 600, 300, 'left'), pp(0, 0, 240, 1500, 0, 'left'))
    yield 'probe-y12', document(pp(0, 0, 240, 600, 0, 'left'), pp(0, 0, 240, 1500, 500, 'left'))
    yield 'probe-y13', document(pp(0, 0, 240, 600, 0, 'right'), pp(0, 0, 240, 0, 0, 'left'))
    yield 'probe-y14', document(pp(0, 0, 240, 0, 0, 'center'), pp(0, 0, 240, 0, 0, 'both'))
    yield 'probe-y15-three', package(
        lead + p(words(25) + ' ', pp(140, 260, 240, 600, 300, 'left'), True) + p(words(25, 3) + ' ', pp(380, 180, 240, 2400, 700, 'left'), True)
        + p(words(25, 5), pp(460, 340, 240, 1500, -400, 'left')) + tail)


def small_caps_cases():
    sizes = (4, 5, 6, 7, 8, 9, 9.5, 10, 10.5, 11, 11.5, 12, 13, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72)
    for font in ('Times New Roman', 'Arial'):
        fonts = f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/>'
        body = ''
        for size in sizes:
            properties = f'{fonts}<w:sz w:val="{int(size * 2)}"/><w:szCs w:val="{int(size * 2)}"/>'
            body += para(run('L' + 'l' * 30 + 'L', properties + '<w:smallCaps/>'))
        yield f'probe-sc-{font.split()[0].lower()}', package(body)
    yield 'probe-sc-mixed', package(
        para(run('Hamburg Efonstiv Quick Brown Fox 123 jumps.', '<w:smallCaps/>'))
        + para(run('Bold Small Caps here.', '<w:b/><w:smallCaps/>'))
        + para(run('Italic Small Caps here.', '<w:i/><w:smallCaps/>'))
        + para(run('Normal ') + run('Super Small Caps', '<w:smallCaps/><w:vertAlign w:val="superscript"/>') + run(' tail'))
        + para(run('Normal ') + run('Sub Small Caps', '<w:smallCaps/><w:vertAlign w:val="subscript"/>') + run(' tail'))
        + para(run(words(70).title(), '<w:smallCaps/><w:sz w:val="22"/>'))
        + para(run(words(70).title(), '<w:smallCaps/><w:sz w:val="28"/><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>')))
    # Does a line of small capitals alone take the reduced or the full font's height?
    body = ''
    for size in (12, 24, 36):
        properties = f'<w:sz w:val="{size * 2}"/>'
        small = para(run('lower only', properties + '<w:smallCaps/>'))
        body += para(run('Plain line', properties)) + small + small + para(run('Plain line', properties))
    yield 'probe-sc-line-height', package(body)


def small_caps_class_cases():
    small, plain = '<w:smallCaps/><w:sz w:val="48"/>', '<w:sz w:val="48"/>'
    accented = '\u00c0\u00c9\u00ce \u00e0\u00e9\u00ee \u00df \u00f1'
    rows = ['AB CD EF GH', '12 34 56 78', '1,2.3;4:5!6?7', '(A) [B] {C} -D- /E/', 'a1b2c3d4', 'x,y.z;w:v!u?t', 'A   B', 'a   b',
            '1   2', accented]
    body = ''
    for row in rows:
        body += para(run(row, small)) + para(run(row if row == accented else row.upper(), plain))
    yield 'probe-sc2-classes', package(body)
    yield 'probe-sc2-justified', package(''.join(
        para(run(words(40).title(), f'<w:smallCaps/><w:sz w:val="{size}"/>'), BOTH) for size in (20, 24, 30)))
    tab = '<w:r><w:rPr><w:smallCaps/></w:rPr><w:tab/></w:r>'
    yield 'probe-sc2-tabs-underline', package(
        para(run('one two', '<w:smallCaps/><w:u w:val="single"/>') + tab + run('Three Four', '<w:smallCaps/><w:strike/>'))
        + para(run('lower only line', '<w:smallCaps/>') + '<w:r><w:rPr><w:smallCaps/></w:rPr><w:br/></w:r>'
               + run('second lower', '<w:smallCaps/>')))


def position_cases():
    separator = para('Plain separator.')

    def block(first, rest=''):
        return para(first + run(words(30), rest)) + separator

    body = ''
    for value in (24, 12, 6, 2, 40, -24, -12, -6, -2, -40):
        body += block(run(f'Shift{value} ', f'<w:position w:val="{value}"/>'))
    yield 'probe-pos-magnitudes', package(body)
    body = ''
    for size, value in ((20, 12), (20, 40), (40, 12), (40, -12), (16, -6), (72, 40), (72, -40)):
        sized = f'<w:sz w:val="{size}"/>'
        body += para(run(f'Shift{value}at{size // 2} ', sized + f'<w:position w:val="{value}"/>') + run(words(30), sized)) + separator
    yield 'probe-pos-sizes', package(body)
    # Small raised or lowered text in a line of bigger text and the reverse.
    body = ''
    for size, value in ((12, 12), (12, -12), (12, 30), (12, -30), (48, 12), (48, -12), (16, 8), (16, -8)):
        body += block(run(f'Sz{size // 2}shift{value} ', f'<w:sz w:val="{size}"/><w:position w:val="{value}"/>'))
    yield 'probe-pos-mixed-size', package(body)
    # A whole line shifted, then a plain one.
    body = ''
    for value in (24, -24, 8, -8):
        body += para(run(words(8), f'<w:position w:val="{value}"/>')) + separator
    for value in (24, -24):
        body += para(run(words(30), f'<w:position w:val="{value}"/>')) + separator
    body += para(run('Up ', '<w:position w:val="24"/>') + run('down ', '<w:position w:val="-24"/>')
                 + run('up6 ', '<w:position w:val="12"/>') + run(words(30)))
    yield 'probe-pos-whole-line', package(body)
    body = ''
    for rule, line in (('exact', 400), ('atLeast', 400), ('auto', 360), ('auto', 480)):
        body += para(run('Raised ', '<w:position w:val="24"/>') + run('lowered ', '<w:position w:val="-24"/>') + run(words(30)),
                     line_spacing(line, rule)) + separator
    yield 'probe-pos-line-rules', package(body)
    body = ''
    for fonts in (ARIAL, COURIER):
        for value in (24, -24, 7, -7):
            body += (para(run(f'Shift{value} ', fonts + f'<w:position w:val="{value}"/>') + run(words(30), fonts))
                     + para(run('Plain separator.', fonts)))
    yield 'probe-pos-fonts', package(body)


def scale_cases():
    text = words(70)
    letters = 'l' * 60 + ' ' + 'm' * 30 + ' ' + 'i' * 40
    for font, tag in (('Times New Roman', 'tnr'), ('Arial', 'arial')):
        fonts = f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}"/>'
        for scale in (33, 50, 66, 80, 90, 110, 150):
            scaled = fonts + f'<w:w w:val="{scale}"/>'
            yield f'probe-scale-{tag}-{scale}', package(para(run(text, scaled)) + para(run(letters, scaled)))
    for size in (16, 20, 22, 28, 40):
        yield f'probe-scale-size-{size}', package(''.join(
            para(run(text, f'<w:sz w:val="{size}"/><w:w w:val="{scale}"/>')) for scale in (50, 80)))
    for value in (-10, -20, -5, -30, 10, 20, 40, 3):
        tracked = f'<w:spacing w:val="{value}"/>'
        yield 'probe-' + f'track-{value}'.replace('-', 'm'), package(
            para(run(text, tracked))
            + para(run(text, tracked), BOTH)
            + para(run(letters, tracked))
            + para(run('Tracked ', tracked) + run('plain tail ') + run('tracked end', tracked), RIGHT)
            + para(run('Tracked centered', tracked), CENTER))


def tracking_fit_cases():
    """The right indent moves the edge across the end of `rho` in tenths of a
    point, to find where a tracked word stops fitting."""
    for value in (0, -10, -20, 10, 20, 40):
        # Sixty `n` of 6pt, a space of 3pt, then `r`, `h` and an `o` without its tracking.
        end = 1440 + 60 * (120 + value) + (60 + value) + (80 + value) + (120 + value) + 120
        body = ''.join(
            para(run('n' * 60 + ' rho omega', f'<w:spacing w:val="{value}"/>'), f'<w:ind w:right="{10800 - end - step}"/>')
            for step in range(-24, 26, 2))
        yield 'probe-' + f'trackfit-{value}'.replace('-', 'm', 1).replace('-', 'n'), package(body)


# --- frames: automatic widths, drop caps and fixed page margins

FRAME = 'w:hSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin"'
FRAME_AT = FRAME + ' w:y="1"'


def frame_auto_width_cases():
    tail = para(words(150, 4)) + para(words(60, 6))
    frame = f'<w:framePr {FRAME_AT}/>'
    documents = {
        'three-words': para(words(3), frame) + tail,
        'six-words': para(words(6, 3), frame) + tail,
        'right': para(words(4, 1), f'<w:framePr {FRAME_AT} w:xAlign="right"/>') + tail,
        'center': para(words(2, 5), f'<w:framePr {FRAME_AT} w:xAlign="center"/>') + tail,
        'two-paragraphs': para(words(2), frame) + para(words(5, 2), frame) + tail,
        'arial-large': para(run(words(3, 2), ARIAL + '<w:sz w:val="34"/>'), frame) + tail,
        'lead-in': para(words(12)) + para(words(4, 2), frame) + tail,
    }
    for name, body in documents.items():
        yield f'probe-autowidth-{name}', package(body)


def frame_auto_width_lines_cases():
    tail = para(words(150, 4)) + para(words(60, 6))
    frame = f'<w:framePr {FRAME_AT}/>'
    right = f'<w:framePr {FRAME_AT} w:xAlign="right"/>'
    flowing = f'<w:framePr {FRAME}/>'
    documents = {
        'line-break': para(run(words(2)) + LINE_BREAK + run(words(3, 2)), frame) + tail,
        'two-paragraphs-right': para(words(2), right) + para(words(5, 2), right) + tail,
        'three-paragraphs': ''.join(para(words(2, seed), frame) for seed in (0, 2, 4)) + tail,
        'two-paragraphs-no-y': para(words(2), flowing) + para(words(5, 2), flowing) + tail,
        'long-wraps': para(words(40), frame) + tail,
    }
    for name, body in documents.items():
        yield f'probe-autowidth2-{name}', package(body)


def drop_cap_cases():
    text_frame = 'w:wrap="around" w:vAnchor="text" w:hAnchor="text"'

    def dropped(letter, frame, size=117, position=-10, line=827, spacing=True, after=None):
        exact = line_spacing(line, 'exact') if spacing else ''
        return (para(run(letter, f'<w:position w:val="{position}"/><w:sz w:val="{size}"/>'),
                     f'<w:keepNext/><w:framePr {frame}/>{exact}<w:textAlignment w:val="baseline"/>')
                + (after if after is not None else para(words(110)) + para(words(40, 5))))

    three = f'w:dropCap="drop" w:lines="3" {text_frame}'
    documents = {
        'lines-two': dropped('A', f'w:dropCap="drop" w:lines="2" {text_frame}', size=78, position=-6, line=552),
        'wide-letter': dropped('W', three),
        'mid-page': lines(5) + dropped('A', three),
        'margin-distance': dropped('B', 'w:dropCap="margin" w:lines="3" w:hSpace="284" w:wrap="around" w:vAnchor="text" w:hAnchor="page"'),
        'auto-spacing': dropped('D', three, spacing=False),
        'short-next': dropped('E', three, after=para(words(8)) + para(words(60, 3)) + para(words(30, 5))),
        'whole-paragraph': para(run(words(40)), f'<w:framePr {three}/>') + para(words(60, 3)),
        'two-letters': dropped('An', three),
        'lines-four-tall': dropped('A', f'w:dropCap="drop" w:lines="4" {text_frame}', size=156, position=-14, line=1104),
    }
    for name, body in documents.items():
        yield f'probe-dropcap-{name}', package(body)


def frame_wrap_cases():
    tail = para(words(110)) + para(words(40, 5))
    wide = f'<w:framePr w:w="2880" {FRAME}/>'
    documents = {
        # A frame exactly two body lines tall, at its place in the flow.
        'exact-two-lines': para(words(3), f'<w:framePr w:w="2880" w:h="552" w:hRule="exact" {FRAME}/>') + tail,
        'auto-one-line': para(words(3), wide) + tail,
        'auto-two-paragraphs': para(words(3), wide) + para(words(3, 2), wide) + tail,
        'auto-width': para(words(3), f'<w:framePr {FRAME}/>') + tail,
    }
    for name, body in documents.items():
        yield f'probe-frames-{name}', package(body)


def fixed_margin_cases():
    body = lines(70)
    tall = {'header1': ('header', lines(8, 'Header')), 'footer1': ('footer', lines(8, 'Footer'))}
    short = {'header1': ('header', lines(1, 'Header')), 'footer1': ('footer', lines(1, 'Footer'))}
    both = reference('header', 'header1') + reference('footer', 'footer1')
    fixed = margins(top=-1440, bottom=-1440)
    yield 'probe-pagesetup-fixed-both-tall', package(body, section(margins=fixed, references=both), stories=tall)
    yield 'probe-pagesetup-fixed-both-short', package(body, section(margins=fixed, references=both), stories=short)
    yield 'probe-pagesetup-fixed-no-stories', package(body, section(margins=fixed))
    yield 'probe-pagesetup-fixed-top-small', package(
        body, section(margins=margins(top=-720, bottom=-720), references=both), stories=tall)
    yield 'probe-pagesetup-fixed-second-section', package(
        lines(60) + section_break(margins=margins(), references=both) + lines(60, 'Second'), section(margins=fixed), stories=tall)


# --- document grid and automatic paragraph spacing

def grid_cases():
    text = words(26)
    for pitch in (312, 360, 400):
        body = lines(2)
        for line in (192, 240, 276, 300, 360, 480, 720):
            body += para(f'auto{line} ' + text, line_spacing(line, 'auto'))
        body += para(run('Big ', '<w:sz w:val="48"/>') + run('auto360 ' + text), line_spacing(360, 'auto'))
        body += para(run('courier276 ' + text, COURIER + '<w:sz w:val="28"/>'), line_spacing(276, 'auto'))
        body += para(run('courier360 ' + text, COURIER + '<w:sz w:val="28"/>'), line_spacing(360, 'auto'))
        body += lines(2, start=3)
        yield f'word-windows-probe-grid-auto-{pitch}', package(body, grid('lines', pitch))
        body = lines(2)
        for line in (280, 320, 400, 500, 700):
            body += para(f'atLeast{line} ' + text, line_spacing(line, 'atLeast'))
        for line in (240, 400):
            body += para(f'exact{line} ' + text, line_spacing(line, 'exact'))
        body += para('free360 ' + text, line_spacing(360, 'auto') + '<w:snapToGrid w:val="0"/>')
        body += para(run('arial8auto360 ' + text, ARIAL + '<w:sz w:val="16"/>'), line_spacing(360, 'auto'))
        body += para(run('size20 ' + text, '<w:sz w:val="40"/>'))
        body += para(run('size20auto276 ' + text, '<w:sz w:val="40"/>'), line_spacing(276, 'auto'))
        body += lines(2, start=3)
        yield f'word-windows-probe-grid-rules-{pitch}', package(body, grid('lines', pitch))

    characters = (
        lines(3) + para(words(40)) + para(run('small ' + words(40), '<w:sz w:val="16"/>'))
        + para(run('large ' + words(20), '<w:sz w:val="48"/>')) + para(run('arial ' + words(30), ARIAL))
        + para(run('courier ' + words(30), COURIER)) + para('a') + para('ab') + para('abc defgh')
        + para(run('one ') + run('bold', '<w:b/>') + run(' three')) + para('centre text', CENTER)
        + para('right text', RIGHT) + para('indent ' + words(30), '<w:ind w:left="720" w:firstLine="360"/>')
        + para('tab\there\tand there') + para('free ' + words(30), '<w:snapToGrid w:val="0"/>')
        + para(run('runfree ' + words(30), '<w:snapToGrid w:val="0"/>')) + lines(2, start=4))
    for kind, tag in (('linesAndChars', 'lc'), ('snapToChars', 'sc')):
        for space in (0, 1024, 2048, 4096, 8192, -1024):
            yield (f'word-windows-probe-{tag}-{space}'.replace('--', '-m'),
                   package(characters, grid(kind, 360, f' w:charSpace="{space}"')))
    yield 'word-windows-probe-lc-nopitch', package(characters, grid('linesAndChars', 360))
    yield 'word-windows-probe-sc-nopitch', package(characters, grid('snapToChars', 360))

    auto = auto_spaced
    page_break = f'<w:p>{BR}</w:p>'
    yield 'word-windows-probe-as-natural', package(''.join(auto(f'Auto {index} ' + words(6, index)) for index in range(60)))
    yield 'word-windows-probe-as-breaks', package(
        auto('first') + para('plain') + page_break + auto('after hard break') + para('plain')
        + auto('page break before', extra='<w:pageBreakBefore/>') + para('plain')
        + '<w:p><w:r><w:t>inline break</w:t><w:br w:type="page"/><w:t>same paragraph</w:t></w:r></w:p>' + auto('after inline')
        + section_break() + auto('after section') + para('plain')
        + section_break(CONTINUOUS) + auto('after continuous') + para('plain'))
    yield 'word-windows-probe-as-explicit-first', package(
        para('explicit first', '<w:spacing w:before="280"/>') + para('plain') + auto('x') + para('plain'))
    yield 'word-windows-probe-as-after-empty', package(para('') + auto('after empty') + para('plain'))
    yield 'word-windows-probe-as-before-only', package(auto('before only first', a=0) + auto('second', a=0) + para('plain'))
    yield 'word-windows-probe-as-values', package(
        auto('first 400', before=400, after=400) + auto('second 400', before=400, after=400) + para('plain')
        + auto('after only', b=0, before=100) + auto('before only', a=0, after=100) + para('plain'))
    yield 'word-windows-probe-as-columns', package(
        auto('col one') + para('plain') + f'<w:p>{CB}</w:p>' + auto('col two') + para('plain'), section(TWO))
    yield 'word-windows-probe-as-table', package(
        one_cell(auto('cell first') + auto('cell second')) + auto('after table') + para('plain'))
    yield 'word-windows-probe-as-header', package(
        auto('body first') + para('plain'), section(references=reference('header', 'header1')),
        stories={'header1': ('header', auto('header first') + auto('header second'))})


def japanese(parts):
    parts = dict(parts)
    parts['word/styles.xml'] = (parts['word/styles.xml'].replace('w:eastAsia="Times New Roman"', 'w:eastAsia="MS Mincho"')
                                .replace('w:eastAsia="en-US"', 'w:eastAsia="ja-JP"'))
    return parts


def grid_follow_up_cases():
    japanese_run = '<w:rFonts w:eastAsia="MS Mincho"/><w:lang w:eastAsia="ja-JP"/>'
    mixed = (para('Line 001') + para(run('Aa\u3042\u3042 Latin words \u3042\u3044\u3046 end', japanese_run))
             + para(run('\u3042\u3044\u3046\u3048\u304a\u304b\u304d\u304f\u3051\u3053', japanese_run))
             + para(run('abc\u3042def\u3044ghi 123\u3046', japanese_run)) + para(run(words(30), japanese_run))
             + para(words(30)) + para('Line 002'))

    for kind, tag in (('linesAndChars', 'lc'), ('snapToChars', 'sc')):
        spaced = package(mixed, grid(kind, 360, ' w:charSpace="2048"'))
        yield f'word-windows-probe-{tag}-cjk-2048', spaced
        yield f'word-windows-probe-{tag}-cjk-ja-2048', japanese(spaced)
        yield f'word-windows-probe-{tag}-cjk-ja-0', japanese(package(mixed, grid(kind, 360)))
    text = words(26)
    for pitch in (312, 360):
        body = lines(2)
        for size, line in ((48, 480), (48, 600), (48, 720), (40, 480), (40, 600), (72, 360), (72, 720)):
            body += para(run(f'size{size // 2}auto{line} ' + text, f'<w:sz w:val="{size}"/>'), line_spacing(line, 'auto'))
        body += lines(2, start=3)
        yield f'word-windows-probe-grid-tall-{pitch}', package(body, grid('lines', pitch))
    auto = auto_spaced
    continuous = section(CONTINUOUS)
    yield 'word-windows-probe-as-sect-plain-then-auto', package(
        para('plain') + section_break() + auto('auto after break') + para('plain'), continuous)
    yield 'word-windows-probe-as-sect-auto-then-plain', package(
        auto('first') + auto('auto before break') + section_break() + para('plain after break') + para('plain'), continuous)
    yield 'word-windows-probe-as-sect-auto-both', package(
        auto('first') + auto('auto before break') + section_break() + auto('auto after break') + para('plain'), continuous)
    yield 'word-windows-probe-as-empty-between', package(
        auto('first') + auto('auto above') + para('') + auto('auto below') + para('plain'))
    yield 'word-windows-probe-as-nextpage', package(
        auto('first') + para('plain') + section_break() + auto('auto after next page') + para('plain')
        + section_break() + para('') + auto('second on page') + para('plain'))
    yield 'word-windows-probe-as-table-first', package(one_cell(para('cell')) + auto('after table') + para('plain'))
    yield 'word-windows-probe-as-footer', package(
        auto('body first') + para('plain'), section(references=reference('footer', 'footer1')),
        stories={'footer1': ('footer', auto('footer first') + auto('footer second'))})


# --- spacing after a leading page break, and vertical alignment at a section mark

def leading_break_cases():
    same_run = '<w:r><w:br w:type="page"/><w:t>After manual break</w:t></w:r>'
    text = BR + run('After manual break')
    after = lines(3, 'After')

    def spacing(before=0, after=0, extra=''):
        return f'{extra}<w:spacing w:before="{before}" w:after="{after}"/>'

    # The paragraph before ends with a page break.
    for a, b in ((120, 480), (480, 240), (240, 480), (480, 480), (0, 480)):
        document = package(lines(3) + para(run('Head') + BR, spacing(0, a)) + para(text, spacing(b)) + after)
        yield f'lb-term-a{a}-b{b}', document
        if (a, b) in ((120, 480), (480, 240)):
            for mode in (12, 14):
                yield f'lb-term-a{a}-b{b}-compat{mode}', compat(document, mode)
    yield 'lb-term-same-run-a0-b480', package(lines(3) + para(run('Head') + BR) + para(same_run, spacing(480)) + after)
    yield 'lb-term-same-run-a120-b480', package(
        lines(3) + para(run('Head') + BR, spacing(0, 120)) + para(same_run, spacing(480)) + after)
    # The paragraph starts in the middle of a page.
    for a, b in ((120, 480), (480, 240), (480, 480)):
        document = package(lines(3) + para('Prev', spacing(0, a)) + para(text, spacing(b)) + after)
        yield f'lb-mid-a{a}-b{b}', document
        if a == 120:
            for mode in (12, 14):
                yield f'lb-mid-a{a}-b{b}-compat{mode}', compat(document, mode)
    # A page break before the paragraph as well as its leading break.
    for a, b in ((120, 480), (480, 240), (0, 480)):
        document = package(lines(3) + para('Prev', spacing(0, a)) + para(text, spacing(b, 0, '<w:pageBreakBefore/>')) + after)
        yield f'lb-pbb-a{a}-b{b}', document
        for mode in (12, 14):
            yield f'lb-pbb-a{a}-b{b}-compat{mode}', compat(document, mode)
    # The paragraph before holds only a break and has space after.
    yield 'lb-breakonly-a120-b480', package(lines(3) + para(BR, spacing(0, 120)) + para(text, spacing(480)) + after)
    # A natural page top: the first page is full.
    yield 'lb-natural-a120-b480', package(lines(45) + para('Prev', spacing(0, 120)) + para(text, spacing(480)) + after)
    yield 'lb-natural-a0-b480', package(lines(46) + para(text, spacing(480)) + after)
    yield 'lb-double-a120-b480', package(lines(3) + para('Prev', spacing(0, 120)) + para(BR + text, spacing(480)) + after)
    yield 'lb-section-a120-b480', package(
        lines(3) + f'<w:p><w:pPr><w:spacing w:after="120"/>{section()}</w:pPr><w:r><w:t>Mark</w:t></w:r></w:p>'
        + para(text, spacing(480)) + after, section(NEXT_PAGE))
    # Controls without a leading break.
    yield 'lb-ctl-term-a120-b480', package(lines(3) + para(run('Head') + BR, spacing(0, 120)) + para('Spaced', spacing(480)) + after)
    yield 'lb-ctl-mid-a120-b480', package(lines(3) + para('Prev', spacing(0, 120)) + para('Spaced', spacing(480)) + after)


def vertical_alignment_cases():
    second = lines(3, 'Second')
    for align in ('both', 'bottom', 'center'):
        aligned = f'<w:vAlign w:val="{align}"/>'
        yield f'va-{align}-mark', package(lines(5, 'First') + section_break(aligned) + second, section(NEXT_PAGE))
        yield f'va-{align}-text-mark', package(
            lines(4, 'First') + f'<w:p><w:pPr>{section(aligned)}</w:pPr><w:r><w:t>First 005</w:t></w:r></w:p>' + second,
            section(NEXT_PAGE))
        yield f'va-{align}-table-mark', package(lines(4, 'First') + TABLE + section_break(aligned) + second, section(NEXT_PAGE))
    aligned = '<w:vAlign w:val="both"/>'
    yield 'va-both-two-pages-mark', package(lines(60, 'First') + section_break(aligned) + second, section(NEXT_PAGE))
    yield 'va-both-full-page-mark', package(lines(46, 'First') + section_break(aligned) + second, section(NEXT_PAGE))
    yield 'va-both-final-section', package(lines(5, 'First') + section_break() + lines(60, 'Second'), section(NEXT_PAGE + aligned))


# --- notes, note marks and header and footer stories

def note_advance_cases():
    text = '\u2020' * 10 + '1111111111' + 'HHHHHHHHHH' + 'aaaaaaaaaa'
    body = ''.join(para(run(text, f'<w:sz w:val="{size}"/>')) for size in (16, 13, 14, 15, 17, 19, 21, 24))
    body += ''.join(
        para(run('X', f'<w:sz w:val="{size}"/>') + run(text, f'<w:sz w:val="{size}"/>{SUPERSCRIPT}'))
        for size in (24, 20, 21, 22, 26, 28, 32, 36))
    yield 'adv-times', package(body)


def story_spacing_cases():
    references = reference('header', 'header1') + reference('footer', 'footer1')

    def document(header, footer):
        return package(lines(60), section(references=references), stories={'header1': ('header', header), 'footer1': ('footer', footer)})

    header, footer = para('Header text'), para('Footer text')
    both = '<w:spacing w:before="300" w:after="300"/>'
    yield 'hf-footer-after-600', document(header, para('Footer with space after', '<w:spacing w:after="600"/>'))
    yield 'hf-footer-before-300', document(header, para('Footer with space before', '<w:spacing w:before="300"/>'))
    yield 'hf-footer-before-460', document(header, para('Footer with space before', '<w:spacing w:before="460"/>'))
    yield 'hf-footer-two-paras-between', document(
        header, para('Footer one', '<w:spacing w:after="400"/>') + para('Footer two', '<w:spacing w:before="300"/>'))
    yield 'hf-footer-before-after', document(header, para('Footer both', both))
    yield 'hf-footer-wrapped', document(header, para(words(90)))
    yield 'hf-footer-three-lines', document(header, para('Footer one') + para('Footer two') + para('Footer three'))
    yield 'hf-footer-four-lines', document(header, para('Footer one') + para('Footer two') + para('Footer three') + para('Footer four'))
    yield 'hf-header-before-600', document(para('Header with space before', '<w:spacing w:before="600"/>'), footer)
    yield 'hf-header-before-after', document(para('Header both', both), footer)
    yield 'hf-header-two-paras', document(
        para('Header one', '<w:spacing w:after="400"/>') + para('Header two', '<w:spacing w:before="300" w:after="200"/>'), footer)
    yield 'hf-header-wrapped', document(para(words(90)), footer)
    yield 'hf-footer-exact-line', document(header, para('Footer exact', '<w:spacing w:before="200" w:line="400" w:lineRule="exact"/>'))
    yield 'hf-footer-contextual', document(
        header, para('Footer one', both + '<w:contextualSpacing/>') + para('Footer two', both + '<w:contextualSpacing/>'))

    # A linked story in a section with other margins.
    def story(label):
        return para(run(f'{label} left') + TAB + run('centre') + TAB + run('Page ') + field('PAGE'),
                    tabs(('center', 4680), ('right', 9360)))

    def linked(left, right, header, footer):
        return package(lines(5, 'First') + section_break(references=references) + lines(5, 'Second'),
                       section(margins=margins(right=right, left=left)), stories={'header1': ('header', header), 'footer1': ('footer', footer)})

    yield 'hf-tabs-narrow-both', linked(2880, 2880, story('Header'), story('Footer'))
    yield 'hf-tabs-wide', linked(720, 720, story('Header'), story('Footer'))
    yield 'hf-tabs-center-decimal-left', linked(
        720, 2880,
        para(run('Header left') + TAB + run('centre') + TAB + run('12.50'), tabs(('center', 8000), ('decimal', 9360))),
        para(run('Footer left') + TAB + run('Late'), tabs(('left', 9000))))


def note_mark_cases():
    def mark(index, size):
        return f'<w:r><w:rPr><w:sz w:val="{size}"/>{SUPERSCRIPT}</w:rPr><w:footnoteReference w:id="{index}"/></w:r>'

    def note(index, size):
        own = f'<w:r><w:rPr><w:sz w:val="{size}"/>{SUPERSCRIPT}</w:rPr><w:footnoteRef/></w:r>'
        return f'<w:footnote w:id="{index}">{para(own + run(" Note", f"""<w:sz w:val="{size}"/>"""))}</w:footnote>'

    for numbers in ('chicago', 'lowerRoman', 'decimal'):
        for size in (18, 20, 21, 22, 24, 28):
            count = 16 if numbers != 'decimal' else 12
            sized = f'<w:sz w:val="{size}"/>'
            body = ''.join(para(run('Para', sized) + mark(index + 2, size) + run(' tail', sized)) for index in range(count))
            yield f'marks-{numbers}-{size}', package(
                body, section(notes=f'<w:footnotePr><w:numFmt w:val="{numbers}"/></w:footnotePr>'),
                notes={'footnotes': ''.join(note(index + 2, size) for index in range(count))})


def note_cases():
    def note(kind, index, text, mark=SUPERSCRIPT, properties='', extra=''):
        tag = kind[:-1]
        own = f'<w:r><w:rPr>{mark}</w:rPr><w:{tag}Ref/></w:r>'
        return f'<w:{tag} w:id="{index}">{para(own + run(" " + text), properties)}{extra}</w:{tag}>'

    def ref(kind, index, mark=SUPERSCRIPT):
        return f'<w:r><w:rPr>{mark}</w:rPr><w:{kind[:-1]}Reference w:id="{index}"/></w:r>'

    def body(kind, count=6, spread=12, mark=SUPERSCRIPT, base=2, properties=''):
        return ''.join(
            para(run(f'Paragraph {index} ' + words(30, index), properties) + ref(kind, index + base, mark)
                 + run(' ' + words(spread, index + 3), properties))
            for index in range(count))

    def notes(kind, count=6, length=10, **options):
        return ''.join(note(kind, index + 2, f'Note {index} ' + words(length, index), **options) for index in range(count))

    styles = ('<w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/><w:basedOn w:val="Normal"/>'
              '<w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr></w:style>'
              '<w:style w:type="character" w:styleId="FootnoteReference"><w:name w:val="footnote reference"/>'
              '<w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>')
    styled = '<w:rStyle w:val="FootnoteReference"/>'
    yield 'notes-styled', package(
        body('footnotes', 14, 40, styled),
        notes={'footnotes': notes('footnotes', 14, 30, mark=styled, properties='<w:pStyle w:val="FootnoteText"/>')}, styles=styles)
    yield 'notes-multi-paragraph', package(body('footnotes', 8, 30), notes={'footnotes': ''.join(
        note('footnotes', index + 2, f'Note {index} ' + words(12, index), extra=para('Second paragraph of note ' + words(25, index)))
        for index in range(8))})
    yield 'notes-very-long-split', package(
        body('footnotes', 4, 30) + lines(30) + body('footnotes', 2, 20, base=6), notes={'footnotes': notes('footnotes', 6, 220)})
    yield 'notes-two-columns', package(body('footnotes', 14, 40), section(TWO), notes={'footnotes': notes('footnotes', 14, 16)})
    yield 'notes-both-kinds', package(
        body('footnotes', 5, 20) + body('endnotes', 5, 20),
        notes={'footnotes': notes('footnotes', 5, 14), 'endnotes': notes('endnotes', 5, 14)})
    yield 'notes-restart-section', package(
        body('footnotes', 5, 20) + section_break() + body('footnotes', 5, 20, base=7),
        section(notes='<w:footnotePr><w:numRestart w:val="eachSect"/></w:footnotePr>'), notes={'footnotes': notes('footnotes', 10, 14)})
    at_section_end = '<w:endnotePr><w:pos w:val="sectEnd"/><w:numFmt w:val="decimal"/></w:endnotePr>'
    yield 'notes-endnotes-sect-end', package(
        body('endnotes', 5, 20) + section_break(notes=at_section_end) + body('endnotes', 5, 20, base=7),
        section(notes=at_section_end), notes={'endnotes': notes('endnotes', 10, 14)},
        settings='<w:defaultTabStop w:val="720"/><w:endnotePr><w:pos w:val="sectEnd"/></w:endnotePr>')
    for family, key in (('Arial', 'arial'), ('Courier New', 'courier')):
        fonts = f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}"/><w:sz w:val="22"/>'
        yield f'notes-{key}-11', package(
            body('footnotes', mark=fonts + SUPERSCRIPT, properties=fonts),
            notes={'footnotes': ''.join(
                f'<w:footnote w:id="{index + 2}">'
                + para(f'<w:r><w:rPr>{fonts}{SUPERSCRIPT}</w:rPr><w:footnoteRef/></w:r>' + run(' Note ' + words(10, index), fonts))
                + '</w:footnote>' for index in range(6))})
    yield 'notes-many-fill-page', package(body('footnotes', 30, 20), notes={'footnotes': notes('footnotes', 30, 30)})
    yield 'notes-sub-super-text', package(''.join(
        para(run('Water H') + run('2', '<w:vertAlign w:val="subscript"/>') + run('O and E=mc') + run('2', SUPERSCRIPT)
             + run(' ' + words(30, index)))
        for index in range(6)))


def line_note(index, count, properties=''):
    """A footnote of `count` lines separated by line breaks."""
    body = LINE_BREAK.join(run(f'{" " if line == 0 else ""}Note {index} line {line + 1}') for line in range(count))
    return f'<w:footnote w:id="{index}">{para(f"<w:r>{SUP}<w:footnoteRef/></w:r>" + body, properties)}</w:footnote>'


def reference_line_document(body_lines, reference_line, fillers, properties='', note_lines=2, after=8):
    """One paragraph of `body_lines` lines after `fillers` lines, with the
    reference to a footnote at the end of its line `reference_line`."""
    content = []
    for line in range(1, body_lines + 1):
        content.append(run(f'Body line {line}'))
        if line == reference_line:
            content.append(f'<w:r>{SUP}<w:footnoteReference w:id="2"/></w:r>')
        if line < body_lines:
            content.append(LINE_BREAK)
    body = lines(fillers) + para(''.join(content), properties) + lines(after, 'After')
    return package(body, notes={'footnotes': line_note(2, note_lines)})


def reference_line_cases():
    document = reference_line_document
    yield 'refline-a-l4-ref2-short1', document(4, 2, 42)
    yield 'refline-a-l4-ref2-fits', document(4, 2, 41)
    yield 'refline-b-l5-ref5-short1', document(5, 5, 39)
    yield 'refline-c-l5-ref3-short1', document(5, 3, 41)
    yield 'refline-d-l3-ref3-short1', document(3, 3, 41)
    yield 'refline-e-l5-ref4-short1', document(5, 4, 40)
    yield 'refline-g-l5-ref2-short1', document(5, 2, 42)
    yield 'refline-h-l6-ref1-short1', document(6, 1, 43)
    yield 'refline-i-l2-ref2-short1', document(2, 2, 42)
    yield 'refline-j-l1-ref1-short1', document(1, 1, 43)
    yield 'refline-k-l6-ref3-short2', document(6, 3, 42)
    yield 'refline-nowidow-a-l4-ref2-short1', document(4, 2, 42, NO_WIDOW)
    yield 'refline-nowidow-b-l5-ref5-short1', document(5, 5, 39, NO_WIDOW)
    yield 'refline-nowidow-d-l3-ref3-short1', document(3, 3, 41, NO_WIDOW)


def script_cases():
    for family, key in (('Times New Roman', 'times'), ('Courier New', 'courier')):
        for suffix, face in (('regular', ''), ('bold', '<w:b/>'), ('italic', '<w:i/>'), ('bold-italic', '<w:b/><w:i/>')):
            for control in (False, True):
                body = ''
                for size in range(12, 61):
                    properties = f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}"/>{face}<w:sz w:val="{size}"/>'
                    for effect in ('', SUPERSCRIPT, '<w:vertAlign w:val="subscript"/>'):
                        body += para(run('Base ', properties) + run('HHHHHHHHHH', properties + ('' if control else effect))
                                     + run(' Tail', properties))
                yield f'script-{key}-{suffix}{"-control" if control else ""}', package(body)


def note_split_cases():
    def document(count, room, properties='', early=0):
        # Each early paragraph is one body line and a note of one line.
        fillers = 44 - room - early - early
        body = (''.join(para(run(f'Early {index}') + f'<w:r>{SUP}<w:footnoteReference w:id="{index + 10}"/></w:r>')
                        for index in range(early))
                + lines(fillers) + para(run('Reference line') + f'<w:r>{SUP}<w:footnoteReference w:id="2"/></w:r>')
                + lines(10, 'After'))
        notes = ''.join(line_note(index + 10, 1) for index in range(early)) + line_note(2, count, properties)
        return package(body, notes={'footnotes': notes})

    for count in (2, 3, 4, 5, 6):
        for room in range(1, count + 1):
            yield f'split-n{count}-room{room}', document(count, room)
    for count, room in ((2, 1), (3, 1), (3, 2), (4, 1), (4, 3), (5, 1), (5, 4)):
        yield f'split-nowidow-n{count}-room{room}', document(count, room, NO_WIDOW)
    # Two earlier notes of one line on the page, so the separator already stands.
    for count, room in ((2, 1), (3, 1), (3, 2), (4, 1), (4, 2), (4, 3), (5, 1), (5, 4)):
        yield f'split-early-n{count}-room{room}', document(count, room, early=2)


def note_sweep_cases():
    for fillers in range(30, 47):
        yield f'sweep-l1-k{fillers}', reference_line_document(1, 1, fillers)
    for fillers in range(38, 46):
        yield f'sweep-l2ref2-k{fillers}', reference_line_document(2, 2, fillers)
        yield f'sweep-l4ref2-k{fillers}', reference_line_document(4, 2, fillers)
        yield f'sweep-l5ref5-k{fillers}', reference_line_document(5, 5, fillers)


def note_tail_cases():
    for fillers in range(32, 37):
        yield f'tail-a10-k{fillers}', reference_line_document(1, 1, fillers, after=10)
    for after in (9, 11, 12):
        yield f'tail-a{after}-k34', reference_line_document(1, 1, 34, after=after)
    yield 'tail-a10-n3-k33', reference_line_document(1, 1, 33, note_lines=3, after=10)
    yield 'tail-a10-n4-k32', reference_line_document(1, 1, 32, note_lines=4, after=10)


# --- pagination: space before at page and column tops, section marks, column balance

SPACED = '<w:spacing w:before="480" w:after="480"/>'
SPACE_BEFORE = '<w:spacing w:before="480"/>'


def space_before_cases():
    after = lines(3, 'After')
    spaced = para('Spaced paragraph', SPACED)
    manual = para(BR + run('After manual break'), SPACE_BEFORE)
    yield 'sb-first-para', package(spaced + after)
    for mode in (11, 12, 14):
        yield f'sb-natural-compat{mode}', compat(package(lines(46) + spaced + after), mode)
    for mode in (12, 14):
        yield f'sb-pbb-compat{mode}', compat(
            package(lines(3) + para('Break before', '<w:pageBreakBefore/>' + SPACE_BEFORE) + after), mode)
        yield f'sb-manual-compat{mode}', compat(package(lines(3) + manual + after), mode)
    yield 'sb-mid-break', package(lines(3) + para(run('Head') + BR + run('Tail'), SPACED) + after)
    yield 'sb-break-end-prev', package(lines(3) + para(run('Head') + BR) + spaced + after)
    yield 'sb-break-only-prev', package(lines(3) + para(BR) + spaced + after)
    yield 'sb-break-only-prev-spaced', package(lines(3) + para(BR, SPACED) + spaced + after)
    yield 'sb-col-natural', package(lines(46) + spaced + after, section(TWO))
    yield 'sb-col-break-own', package(lines(3) + para(CB + run('After column break'), SPACE_BEFORE) + after, section(TWO))
    yield 'sb-col-break-mid', package(lines(3) + para(run('Head') + CB + run('Tail'), SPACED) + after, section(TWO))
    yield 'sb-col-break-prev', package(lines(3) + para(run('Head') + CB) + spaced + after, section(TWO))
    yield 'sb-section-nextpage', package(lines(3) + section_break() + spaced + after, section(NEXT_PAGE))
    yield 'sb-section-continuous-pagetop', package(lines(46) + section_break() + spaced + after, section(CONTINUOUS))
    yield 'sb-section-continuous-mid', package(lines(3) + section_break() + spaced + after, section(CONTINUOUS))
    yield 'sb-keepnext-moved', package(lines(44) + para('Heading', '<w:keepNext/>' + SPACE_BEFORE) + para(words(95)) + after)
    yield 'sb-two-spaced', package(lines(46) + spaced + para('Spaced two', SPACED) + after)
    yield 'sb-section-leading-break', package(lines(3) + section_break() + manual + after, section(NEXT_PAGE))
    yield 'sb-double-break', package(lines(3) + para(BR + BR + run('After two breaks'), SPACE_BEFORE) + after)
    yield 'sb-break-foot', package(lines(46) + manual + after)
    yield 'sb-break-foot-45', package(lines(45) + manual + after)
    yield 'sb-multi-line-natural', package(lines(46) + para(words(40), SPACED) + after)
    yield 'sb-split-para', package(lines(43) + para(words(95), SPACED) + after)
    yield 'sb-mid-break-two', package(lines(3) + para(run('Head') + BR + run('Mid') + BR + run('Tail'), SPACED) + after)
    yield 'sb-break-own-line', package(lines(3) + para(run('Head') + LINE_BREAK + BR + run('Tail'), SPACED) + after)


def space_before_follow_up_cases():
    after = lines(3, 'After')
    spaced = para('Spaced paragraph', SPACED)
    yield 'sb2-inline-break-at-top', package(lines(46) + para(run('Head') + BR + run('Tail'), SPACED) + after)
    yield 'sb2-col-natural-midpage', package(
        lines(3, 'First') + section_break() + lines(43) + spaced + after, section(CONTINUOUS + TWO))
    yield 'sb2-col-break-own-one-column', package(lines(3) + para(CB + run('After column break'), SPACE_BEFORE) + after)
    yield 'sb2-leading-break-after-break', package(
        lines(3) + para(run('Head') + BR) + para(BR + run('After manual break'), SPACE_BEFORE) + after)
    yield 'sb2-leading-break-natural-top', package(lines(46) + para(BR + run('After manual break'), SPACED) + after)
    yield 'sb2-table-top', package(lines(46) + spaced + after + TABLE + para('End'))
    yield 'sb2-after-table-natural', package(lines(45) + ONE_LINE_TABLE + spaced + after)
    yield 'sb2-leading-break-after', package(lines(3) + para(BR + run('After manual break'), SPACED) + after)
    yield 'sb2-leading-break-two-lines', package(lines(3) + para(BR + run(words(40)), SPACED) + after)


def section_mark_cases():
    first, second = lines(3, 'First'), lines(3, 'Second')
    mark = section_break()
    yield 'sm-continuous-plain', package(first + mark + second, section(CONTINUOUS))
    yield 'sm-nextpage-plain', package(first + mark + second, section(NEXT_PAGE))
    yield 'sm-nextpage-full', package(lines(46) + mark + second, section(NEXT_PAGE))
    yield 'sm-nextpage-full-45', package(lines(45) + mark + second, section(NEXT_PAGE))
    yield 'sm-continuous-full', package(lines(46) + mark + second, section(CONTINUOUS))
    yield 'sm-continuous-45', package(lines(45) + mark + second, section(CONTINUOUS))
    yield 'sm-continuous-spacing', package(
        first + f'<w:p><w:pPr><w:spacing w:before="240" w:after="240"/>{section()}</w:pPr></w:p>' + second, section(CONTINUOUS))
    yield 'sm-continuous-big-mark', package(
        first + f'<w:p><w:pPr><w:rPr><w:sz w:val="48"/></w:rPr>{section()}</w:pPr></w:p>' + second, section(CONTINUOUS))
    yield 'sm-continuous-first-in-section', package(first + mark + section_break(CONTINUOUS) + second, section(CONTINUOUS))
    yield 'sm-continuous-three-marks', package(
        first + mark + section_break(CONTINUOUS) + section_break(CONTINUOUS) + second, section(CONTINUOUS))
    yield 'sm-continuous-doc-start', package(mark + second, section(CONTINUOUS))
    yield 'sm-continuous-after-table', package(first + TABLE + mark + second, section(CONTINUOUS))
    yield 'sm-continuous-after-empty', package(first + para('') + mark + second, section(CONTINUOUS))
    yield 'sm-continuous-cols-same', package(
        lines(10, 'First') + section_break(TWO) + lines(10, 'Second'), section(CONTINUOUS + TWO))
    yield 'sm-continuous-cols-1to2', package(first + mark + lines(10, 'Second'), section(CONTINUOUS + TWO))
    yield 'sm-continuous-cols-2to1', package(lines(10, 'First') + section_break(TWO) + second, section(CONTINUOUS))
    yield 'sm-continuous-text-mark', package(
        first + f'<w:p><w:pPr>{section()}</w:pPr>{run("Mark text")}</w:p>' + second, section(CONTINUOUS))
    yield 'sm-continuous-space-mark', package(
        first + f'<w:p><w:pPr>{section()}</w:pPr>{run(" ")}</w:p>' + second, section(CONTINUOUS))
    yield 'sm-continuous-emptyrun-mark', package(
        first + f'<w:p><w:pPr>{section()}</w:pPr><w:r><w:t></w:t></w:r></w:p>' + second, section(CONTINUOUS))
    yield 'sm-continuous-after-spaced', package(
        first + para('Spaced', SPACED) + mark + para('Spaced next', SPACED) + second, section(CONTINUOUS))
    yield 'sm-evenpage-full', package(lines(46) + mark + second, section('<w:type w:val="evenPage"/>'))
    centered = '<w:vAlign w:val="center"/>'
    yield 'sm-continuous-valign', package(first + section_break(centered) + second, section(CONTINUOUS + centered))
    numbered = '<w:lnNumType w:countBy="1"/>'
    yield 'sm-continuous-linenum-1', package(first + section_break(numbered) + second, section(CONTINUOUS + numbered))
    yield 'sm-nextpage-linenum-1', package(first + section_break(numbered) + second, section(NEXT_PAGE + numbered))


def section_mark_follow_up_cases():
    first, second = lines(3, 'First'), lines(3, 'Second')
    for align in ('center', 'bottom'):
        aligned = f'<w:vAlign w:val="{align}"/>'
        yield f'sm2-nextpage-valign-{align}', package(first + section_break(aligned) + second, section(NEXT_PAGE))
        yield f'sm2-continuous-valign-{align}-only', package(first + section_break(aligned) + second, section(CONTINUOUS))
    yield 'sm2-nextpage-full-spacing', package(
        lines(46) + f'<w:p><w:pPr><w:spacing w:before="240" w:after="240"/>{section()}</w:pPr></w:p>' + second, section(NEXT_PAGE))
    numbered = '<w:lnNumType w:countBy="1" w:restart="continuous"/>'
    yield 'sm2-nextpage-linenum-continuous', package(first + section_break(numbered) + second, section(NEXT_PAGE + numbered))
    yield 'sm2-nextpage-first-in-section-valign', package(
        first + section_break() + section_break(NEXT_PAGE + '<w:vAlign w:val="bottom"/>') + second, section(NEXT_PAGE))
    yield 'sm2-nextpage-after-table-full', package(lines(45) + ONE_LINE_TABLE + section_break() + second, section(NEXT_PAGE))
    yield 'sm2-continuous-after-table-full', package(lines(45) + ONE_LINE_TABLE + section_break() + second, section(CONTINUOUS))
    yield 'sm2-continuous-keepnext-prev', package(
        lines(2, 'First') + para('Kept', '<w:keepNext/>') + section_break() + second, section(CONTINUOUS))
    yield 'sm2-continuous-jc-ind-mark', package(
        first + f'<w:p><w:pPr><w:ind w:left="720"/><w:jc w:val="center"/>{section()}</w:pPr></w:p>' + second, section(CONTINUOUS))
    yield 'sm2-continuous-two-empty', package(first + para('') + para('') + section_break() + second, section(CONTINUOUS))


def continuous_margin_cases():
    a, b = para(words(80)), para(words(80, 3))
    mark = section_break()
    wide = margins(left=2880, right=2880)
    yield 'cm-reverse', package(a + section_break(margins=wide) + b, section(CONTINUOUS))
    yield 'cm-three', package(a + mark + b + section_break(CONTINUOUS, margins=wide) + a, section(CONTINUOUS))
    yield 'cm-top', package(a + mark + b, section(CONTINUOUS, margins=margins(top=2880)))
    yield 'cm-bottom', package(lines(40) + mark + lines(10, 'Second'), section(CONTINUOUS, margins=margins(bottom=2880)))
    yield 'cm-bottom-smaller', package(lines(40) + mark + lines(10, 'Second'), section(CONTINUOUS, margins=margins(bottom=720)))
    yield 'cm-header-distance', package(a + mark + b, section(CONTINUOUS, margins=margins(header=360, footer=360)))
    yield 'cm-page-size', package(a + mark + b, section(CONTINUOUS, size='<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>'))
    yield 'cm-page-width', package(a + mark + b, section(CONTINUOUS, size='<w:pgSz w:w="10000" w:h="15840"/>'))
    yield 'cm-spill', package(a + mark + para(words(900, 3)), section(CONTINUOUS, margins=wide))
    yield 'cm-spill-top', package(
        a + mark + para(words(900, 3)), section(CONTINUOUS, margins=margins(left=2880, right=2880, top=2880)))
    yield 'cm-cols', package(a + mark + para(words(200, 3)), section(CONTINUOUS + TWO, margins=wide))
    yield 'cm-lines', package(lines(3, 'First') + mark + lines(3, 'Second'), section(CONTINUOUS, margins=wide))
    yield 'cm-gutter', package(a + mark + b, section(CONTINUOUS, margins=margins(gutter=720)))
    yield 'cm-left-only', package(a + mark + b, section(CONTINUOUS, margins=margins(left=2880)))
    yield 'cm-pagetop', package(lines(46) + mark + b, section(CONTINUOUS, margins=wide))


def next_column_cases():
    left, right = lines(10, 'Left'), lines(10, 'Right')
    yield 'nc-fills-both', package(lines(60, 'Left') + section_break(TWO) + right, section(NEXT_COLUMN + TWO))
    yield 'nc-two-to-three', package(left + section_break(TWO) + right, section(NEXT_COLUMN + THREE))
    yield 'nc-one-to-two', package(left + section_break() + right, section(NEXT_COLUMN + TWO))
    yield 'nc-two-to-one', package(left + section_break(TWO) + right, section(NEXT_COLUMN))
    yield 'nc-one-to-one', package(left + section_break() + right, section(NEXT_COLUMN))
    yield 'nc-three-chain', package(
        left + section_break(THREE) + right + section_break(NEXT_COLUMN + THREE) + lines(10, 'Third'), section(NEXT_COLUMN + THREE))
    yield 'nc-text-mark', package(
        lines(9, 'Left') + f'<w:p><w:pPr>{section(TWO)}</w:pPr>{run("Left 010")}</w:p>' + right, section(NEXT_COLUMN + TWO))
    yield 'nc-after-column-break', package(
        lines(5, 'Left') + para(CB + run('Second column')) + section_break(TWO) + right, section(NEXT_COLUMN + TWO))
    yield 'nc-page-two', package(lines(100, 'Left') + section_break(TWO) + right, section(NEXT_COLUMN + TWO))


def next_column_follow_up_cases():
    body = lines(10, 'Left') + section_break(TWO) + lines(10, 'Right')
    for mode in (11, 12, 14):
        yield f'nc2-same-compat{mode}', compat(package(body, section(NEXT_COLUMN + TWO)), mode)
    yield 'nc2-unbalanced-long', package(lines(50, 'Left') + section_break(TWO) + lines(10, 'Right'), section(NEXT_COLUMN + TWO))


def column_balance_cases():
    lead, tail = lines(5, 'Lead') + section_break(), lines(5, 'Tail')

    def document(count):
        return package(lead + lines(count, 'Column') + section_break(CONTINUOUS + TWO) + tail, section(CONTINUOUS))

    for count in (1, 2, 3, 4, 39, 40, 42, 81, 82, 83, 84, 85, 119, 121):
        yield f'bal-n{count}', document(count)
    for count in (40, 41):
        yield f'bal-three-cols-{count}', package(
            lead + lines(count, 'Column') + section_break(CONTINUOUS + THREE) + tail, section(CONTINUOUS))
    yield 'bal-text-mark-40', package(
        lead + lines(39, 'Column') + f'<w:p><w:pPr>{section(CONTINUOUS + TWO)}</w:pPr>{run("Column 040")}</w:p>' + tail,
        section(CONTINUOUS))
    yield 'bal-wrapped', package(
        lead + ''.join(para(words(30, index)) for index in range(9)) + section_break(CONTINUOUS + TWO) + tail, section(CONTINUOUS))
    yield 'bal-final-two-cols-40', package(lines(40, 'Column'), section(TWO))


def pagination_follow_up_cases():
    second = lines(3, 'Second')
    mark = section_break()
    yield 'sm3-first-in-section-full', package(lines(46) + mark + section_break(CONTINUOUS) + second, section(CONTINUOUS))
    yield 'sm3-first-in-section-full-nextpage', package(lines(46) + mark + section_break(CONTINUOUS) + second, section(NEXT_PAGE))
    yield 'sm3-empty-para-full', package(lines(46) + para('') + second)
    parts = package(lines(10, 'Left') + section_break(TWO) + lines(10, 'Right'), section(NEXT_COLUMN + TWO))
    parts['word/settings.xml'] = re.sub(r'<w:compat>.*</w:compat>', '', parts['word/settings.xml'])
    yield 'nc3-no-compat', parts
    yield 'sb3-gap-overflow', package(lines(45) + para('Spaced paragraph', '<w:spacing w:before="720"/>') + lines(3, 'After'))
    yield 'sb3-col-break-own-midpage', package(
        lines(3, 'First') + section_break() + lines(3) + para(CB + run('After column break'), SPACE_BEFORE) + lines(3, 'After'),
        section(CONTINUOUS + TWO))


# --- tabs, line numbers in columns, ordinal numbers and justified lines

def justified_tab_cases():
    first = para(run(words(14)) + TAB + run(words(20, 3)), BOTH)
    three = para(run(words(3, 2)) + TAB + run(words(3, 4)) + TAB + run(words(30, 5)), BOTH)
    long = para(run(words(20, 6)) + TAB + run(words(20, 3)), BOTH)
    late = para(run(words(30, 13)) + TAB + run(words(3, 3)), BOTH)
    yield 'probe-justified-tabs', package(
        first
        + para(TAB + run(words(30, 1)), BOTH)
        + three
        + long
        + para(run(words(14, 7)) + TAB + run(words(8, 3)), BOTH)
        + para(run(words(4, 8)) + TAB + run(words(30, 9)), BOTH + tabs(('right', 4000)))
        + para(run('1.') + TAB + run(words(40, 10)), BOTH + '<w:ind w:left="720" w:hanging="720"/>')
        + para(run(words(16, 11)) + TAB + run(words(2, 3)) + TAB + run(words(20, 12)), BOTH)
        + late
        + para(run(words(12, 14)) + TAB + run(words(30, 3)), BOTH + tabs(('center', 6000))))
    for index, paragraph in enumerate((first, three, long, late)):
        yield f'probe-justified-tabs-arial-{index}', package(paragraph.replace('<w:r><w:t', f'<w:r><w:rPr>{ARIAL}</w:rPr><w:t'))


def right_tab_cases():
    def row(label, *stops, count=2):
        content = run(label)
        for word in ('one', 'two', 'three')[:count]:
            content += TAB + run(word)
        return para(content, tabs(*stops))

    yield 'probe-right-tabs', package(
        row('RA', ('right', 9360), ('right', 10000))
        + row('RB', ('right', 9360))
        + row('RC', ('right', 9000), ('right', 10000))
        + row('RD', ('right', 9360), ('left', 10000))
        + row('RE', ('left', 9360), ('right', 10000))
        + row('RF', ('right', 9361), ('right', 10000))
        + row('RG', ('center', 9360), ('center', 10000))
        + row('RH', ('right', 10000), count=1)
        + row('RI', ('right', 9300), ('right', 9400))
        + row('RJ', ('right', 9359), ('right', 10000))
        + row('RK', ('right', 9000), ('right', 9360), ('right', 10000), count=3)
        + row('RL', ('right', 9360), ('right', 9500), ('right', 10000), count=3)
        + row('RM', ('left', 9000), ('right', 10000))
        + row('RN', ('right', 5000), ('right', 10000))
        + row('RO', ('decimal', 9360), ('decimal', 10000))
        + row('RP', ('right', 9360), ('right', 12000))
        + row('RQ', ('right', 10000), ('right', 11000)))
    yield 'probe-right-tabs-indent', package(''.join(
        para(run(label) + TAB + run('one') + TAB + run('two'), tabs(('right', first), ('right', second)) + '<w:ind w:right="720"/>')
        for label, first, second in (('IA', 8640, 9000), ('IB', 8640, 9360), ('IC', 8000, 9000), ('ID', 9360, 10000),
                                     ('IE', 9000, 9360))))


def column_line_number_cases():
    def numbered(columns, count=100, numbers='w:countBy="1"', **options):
        return package(lines(count), section(f'<w:lnNumType {numbers}/>' + columns, **options))

    yield 'probe-ln-2col-gap0', numbered('<w:cols w:num="2" w:space="0"/>')
    yield 'probe-ln-2col-gap360', numbered('<w:cols w:num="2" w:space="360"/>')
    yield 'probe-ln-2col-gap1440', numbered('<w:cols w:num="2" w:space="1440"/>')
    yield 'probe-ln-3col-gap360', numbered('<w:cols w:num="3" w:space="360"/>', 140)
    yield 'probe-ln-3col-gap720', numbered(THREE, 140)
    yield 'probe-ln-2col-unequal', numbered(
        '<w:cols w:num="2" w:equalWidth="0"><w:col w:w="2880" w:space="720"/><w:col w:w="5760"/></w:cols>')
    yield 'probe-ln-2col-distance360', numbered(TWO, numbers='w:countBy="1" w:distance="360"')
    yield 'probe-ln-1col-explicit', numbered('<w:cols w:num="1" w:space="720"/>', 50)
    yield 'probe-ln-1col-left720', numbered('', 50, margins=margins(left=720))
    yield 'probe-ln-1col-left360', numbered('', 50, margins=margins(left=360))
    yield 'probe-ln-2col-left720', numbered(TWO, margins=margins(left=720))
    yield 'probe-ln-2col-100s', numbered(TWO, numbers='w:countBy="1" w:start="98"')


def ordinal(level='', mark='', defaults='en-US', start=1, count=24, numbers='ordinal', *, indent=1440, east_asia=None,
            normal='', text='%1', item=''):
    """A list of `count` items. The languages are those of the level, of the
    paragraph marks, of the document defaults, of Normal and of the item text."""
    level = f'<w:rPr><w:lang w:val="{level}"/></w:rPr>' if level else ''
    numbering = ('<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>'
                 f'<w:lvl w:ilvl="0"><w:start w:val="{start}"/><w:numFmt w:val="{numbers}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/>'
                 f'<w:pPr><w:ind w:left="{indent}" w:hanging="{indent}"/></w:pPr>{level}</w:lvl></w:abstractNum>'
                 '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
    mark = f'<w:rPr><w:lang w:val="{mark}"/></w:rPr>' if mark else ''
    item = f'<w:lang w:val="{item}"/>' if item else ''
    parts = package(''.join(para(run(f'Item {index}', item), '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>' + mark)
                            for index in range(count)), numbering=numbering)
    language = '<w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/>'
    assert language in parts['word/styles.xml']
    styles = parts['word/styles.xml'].replace(
        language, '' if defaults is None else f'<w:lang w:val="{defaults}" w:eastAsia="{east_asia or defaults}" w:bidi="ar-SA"/>')
    if normal:
        styles = styles.replace(NORMAL, f'{NORMAL}<w:rPr><w:lang w:val="{normal}"/></w:rPr>')
    parts['word/styles.xml'] = styles
    return parts


def ordinal_cases():
    yield 'probe-ord-default-en', ordinal()
    yield 'probe-ord-default-en-99', ordinal(start=99, count=16)
    yield 'probe-ord-level-ja', ordinal(level='ja-JP')
    yield 'probe-ord-default-ja', ordinal(defaults='ja-JP', count=5)
    yield 'probe-ord-default-ja-level-en', ordinal(defaults='ja-JP', level='en-US', count=5)
    yield 'probe-ord-mark-ja', ordinal(mark='ja-JP', count=5)
    yield 'probe-ord-default-ja-mark-en', ordinal(defaults='ja-JP', mark='en-US', count=5)
    yield 'probe-ord-no-lang', ordinal(defaults=None, count=5)
    yield 'probe-ord-default-en-gb', ordinal(defaults='en-GB', count=5)
    yield 'probe-ord-default-fr', ordinal(defaults='fr-FR', count=5)
    yield 'probe-ord-default-de', ordinal(defaults='de-DE', count=5)
    yield 'probe-cardtext-default-en', ordinal(numbers='cardinalText', start=19, count=5)
    yield 'probe-ordtext-default-en', ordinal(numbers='ordinalText', start=19, count=5)
    yield 'probe-cardtext-default-ja', ordinal(numbers='cardinalText', defaults='ja-JP', start=19, count=5)


def tab_reflow_cases():
    for name, properties in (('left', ''), ('both', BOTH)):
        yield f'probe-reflow-{name}', package(
            para(run(words(14, 7)) + TAB + run(words(8, 3)), properties)
            + para(run('Label:') + TAB + run(words(16, 2)), properties)
            + para(run(words(10, 4)) + TAB + run(words(8, 5)), properties + tabs(('left', 5000)))
            + para(run(words(12, 6)) + TAB + run(words(3, 1)) + TAB + run(words(9, 8)), properties)
            + para(run(words(13, 9)) + TAB + run(words(15, 10)), properties))


def shrink_cases():
    """The right indent steps across the width at which a justified line
    draws its spaces together to keep `count` words."""
    def shrink(face, family, size, seed, count):
        width = measure(face, size)
        text = words(40, seed)
        natural, space = width(' '.join(text.split()[:count])), width(' ')
        properties = f'<w:rFonts w:ascii="{family}" w:hAnsi="{family}"/><w:sz w:val="{size * 2}"/>'
        body = ''
        for ratio in (0.10, 0.15, 0.17, 0.19, 0.21, 0.23, 0.24, 0.25, 0.26, 0.27, 0.29, 0.31, 0.33, 0.36, 0.40, 0.50):
            available = round((natural - ratio * space * (count - 1)) * 20)
            body += para(run(text, properties), BOTH + f'<w:ind w:right="{9360 - available}"/>')
        return package(body)

    yield 'probe-shrink-tnr12-a', shrink('times', 'Times New Roman', 12, 0, 9)
    yield 'probe-shrink-tnr12-b', shrink('times', 'Times New Roman', 12, 5, 6)
    yield 'probe-shrink-tnr12-c', shrink('times', 'Times New Roman', 12, 11, 12)
    yield 'probe-shrink-arial12', shrink('arial', 'Arial', 12, 0, 8)
    yield 'probe-shrink-tnr20', shrink('times', 'Times New Roman', 20, 3, 5)
    yield 'probe-shrink-courier10', shrink('courier', 'Courier New', 10, 2, 8)


def admitted_word_document(align, base, last, steps):
    """Lines of `base` words and `last`, whose indent takes two hundredths of
    a 3pt space per gap from the natural width at each of `steps`."""
    first = words(base, base) + ' ' + last
    natural = measure('times', 12)(first)
    body = ''
    for step in steps:
        ratio = step * 0.02
        available = round((natural - ratio * 3 * base) * 20)
        body += para(run(first + ' omega omega omega omega'), f'<w:jc w:val="{align}"/><w:ind w:right="{9360 - available}"/>')
    return package(body)


def shrink_word_cases():
    for base in (6, 10, 14):
        for last in ('a', 'xi', 'rho', 'beta', 'sigma', 'lambda'):
            yield f'probe-shrink2-{base}-{last}', admitted_word_document('both', base, last, range(1, 14))


# --- line break opportunities and distributed alignment

def break_opportunity_cases():
    separators = {
        'hyphen': '-', 'endash': '\u2013', 'emdash': '\u2014', 'slash': '/', 'nbsp': '\u00a0', 'nbhyphen': '\u2011',
        'zwsp': '\u200b', 'ellipsis': '\u2026', 'rsquo': '\u2019', 'rdquo': '\u201d', 'lsquo': '\u2018', 'ldquo': '\u201c',
        'rparen': ')', 'lparen': '(', 'percent': '%', 'dollar': '$', 'plus': '+', 'equals': '=', 'amp': '&', 'at': '@',
        'hash': '#', 'star': '*', 'underscore': '_', 'pipe': '|', 'tilde': '~', 'lt': '<', 'gt': '>', 'bang': '!',
        'question': '?', 'period': '.', 'comma': ',', 'semicolon': ';', 'colon': ':', 'apos': "'", 'quote': '"',
        'softhyphen': '\u00ad', 'emspace': '\u2003', 'thinspace': '\u2009', 'figspace': '\u2007', 'nnbsp': '\u202f',
        'rbracket': ']', 'lbracket': '[', 'backslash': '\\', 'hyphen2': '--',
    }
    names = sorted(separators)
    for start in range(0, len(names), 6):
        body = ''
        for name in names[start:start + 6]:
            separator = separators[name]
            # A chain without spaces, then the same between two-digit numbers.
            body += para(name + ' ' + separator.join(f'ab{index}cd' for index in range(30)))
            body += para(name + ' ' + separator.join(f'{index}{index}' for index in range(10, 60)))
        yield f'probe-breakops-{start // 6}', package(body)

    def text(content):
        return f'<w:t xml:space="preserve">{content}</w:t>'

    soft = ''.join(
        '<w:r>' + text('extra') + '<w:softHyphen/>' + text(f'ordinary{index} syl') + '<w:softHyphen/>' + text('la')
        + '<w:softHyphen/>' + text('ble ') + '</w:r>' for index in range(20))
    yield 'probe-breakops-elements', package(
        para(run('softHyphen-el ') + ''.join(run(f'ab{index}cd') + '<w:r><w:softHyphen/></w:r>' for index in range(30)))
        + para(run('softHyphen-el-samerun ') + '<w:r>' + ''.join(f'<w:t>ab{index}cd</w:t><w:softHyphen/>' for index in range(30)) + '</w:r>')
        + para(run('noBreakHyphen-el ') + '<w:r>' + ''.join(f'<w:t>ab{index}cd</w:t><w:noBreakHyphen/>' for index in range(30)) + '</w:r>')
        + para('')
        + para('<w:r>' + text('soft in words: ') + '</w:r>' + soft) + para('<w:r>' + text('soft justified: ') + '</w:r>' + soft, BOTH))
    # Literal soft hyphens in short words, where a break inside a word would pay off.
    yield 'probe-breakops-words', package(
        para(' '.join(f'ex\u00adtra\u00ador\u00addi\u00adnary{index}' for index in range(30)))
        + para(' '.join(f'aaaa\u00a0bbbb{index}' for index in range(40)))
        + para(' '.join(f'aaaa\u2011bbbb{index}' for index in range(40)))
        + para(' '.join(f'aaaa\u200bbbbb{index}' for index in range(40)))
        + para(' '.join(f'\u2018quoted{index}\u2019 \u201cdouble{index}\u201d' for index in range(25)))
        + para(' '.join(f"'quoted{index}' \"double{index}\" (paren{index}) [brack{index}]" for index in range(15))))


def distributed(right):
    return f'<w:jc w:val="distribute"/><w:ind w:right="{right}"/>'


def distribute_cases():
    # Does a distributed line draw together to admit one more word?
    for base in (6, 10, 14):
        for last in ('a', 'rho', 'sigma'):
            yield f'probe-dist-shrink-{base}-{last}', admitted_word_document('distribute', base, last, range(0, 14))
    # How is the only line of a paragraph spread?
    yield 'probe-dist-last-tnr12', package(''.join(
        para(run(text), distributed(right))
        for text in ('ab cd ef', 'alpha beta gamma delta', 'abcdef', 'a b c d e f g h', 'one two') for right in (0, 3000, 6000)))
    yield 'probe-dist-last-fonts', package(''.join(
        para(run(text, properties), distributed(right))
        for properties in ('<w:sz w:val="48"/>', ARIAL + '<w:sz w:val="20"/>', COURIER, '<w:sz w:val="16"/>')
        for text in ('ab cd ef', 'alpha beta gamma delta') for right in (0, 4000)))
    yield 'probe-dist-paragraphs', package(''.join(
        para(words(40, seed), distributed(right)) for seed, right in ((0, 0), (3, 1000), (5, 2500), (9, 4000))))


def distribute_last_line_cases():
    times = measure('times', 12)
    for name, width, properties in (('tnr12', times, ''), ('arial10', measure('arial', 10), ARIAL + '<w:sz w:val="20"/>')):
        body = ''
        for count in (2, 3, 5, 8, 12):
            text = words(count, count)
            for extra in (1, 3, 6, 12, 25, 50, 100, 200):
                available = round((width(text) + extra) * 20)
                if available <= 9360:
                    body += para(run(text, properties), distributed(9360 - available))
        yield f'probe-dist2-last-{name}', package(body)
    # Inner lines that need a large expansion: a few words, then a word too long to join them.
    body = ''
    for count in (3, 6, 9, 11):
        first = words(count, 2 * count)
        for available in (360, 380, 400, 420, 440, 468):
            if times(first) <= available:
                body += para(run(first + ' ' + 'X' * 41 + ' ' + words(3, 1)), distributed(9360 - available * 20))
    yield 'probe-dist2-inner-tnr12', package(body)
    yield 'probe-dist2-inner-both', package(body.replace('"distribute"', '"both"'))


def distribute_step_cases():
    """Steps of one twip between the last width that admitted the word and
    the first that declined it in `distribute_cases`."""
    width = measure('times', 12)
    for base, last, step in ((14, 'rho', 6), (14, 'sigma', 10), (10, 'rho', 8), (6, 'a', 6), (10, 'a', 3), (14, 'a', 2)):
        first = words(base, base) + ' ' + last
        natural = width(first)
        high = round((natural - step * 0.02 * 3 * base) * 20)
        low = round((natural - (step + 1) * 0.02 * 3 * base) * 20)
        yield f'probe-dist-shrink-{base}-{last}', package(''.join(
            para(run(first + ' omega omega omega omega'), distributed(9360 - available)) for available in range(high, low - 1, -1)))


def distribute_font_cases():
    """Steps of the available width around the point where one more word is
    admitted, for a gap between 1.30 and 1.50 of the natural space."""
    fonts = (
        ('arial10', measure('arial', 10), ARIAL + '<w:sz w:val="20"/>', ((10, 'a'), (10, 'rho'), (6, 'a'))),
        ('cour12', measure('courier', 12), COURIER, ((6, 'a'), (6, 'rho'), (10, 'rho'))),
        ('tnr24', measure('times', 24), '<w:sz w:val="48"/>', ((6, 'a'), (5, 'a'))),
    )
    for name, width, properties, documents in fonts:
        for base, last in documents:
            first = words(base, base) + ' ' + last
            kept, previous = width(first), width(words(base, base))
            high = round((previous + (kept - previous) / 1.30) * 20)
            low = round((previous + (kept - previous) / 1.50) * 20)
            body = ''
            for available in range(high, low - 1, -max(1, (high - low) // 24)):
                if available <= 9360:
                    body += para(run(first + ' omega omega', properties), distributed(9360 - available))
            yield f'probe-dist4-{name}-{base}-{last}', package(body)


# --- round 2: scaled letters, hidden marks before tables, note separators, list languages, last lines, body tabs

NORMAL = '<w:name w:val="Normal"/>'
LISTED = '<w:footnotePr><w:footnote w:id="0"/><w:footnote w:id="1"/></w:footnotePr>'


def scaled_letter_cases():
    """Lines of one letter, long enough to wrap at each size and scale."""
    for font, tag in (('Times New Roman', 'tnr'), ('Arial', 'arial'), ('Courier New', 'cour')):
        fonts = f'<w:rFonts w:ascii="{font}" w:hAnsi="{font}"/>'
        for size in (16, 20, 21, 24, 28, 40):
            body = ''
            for scale in (33, 50, 80, 150):
                for letter in 'nim':
                    count = int(1100 * 24 / size * 50 / scale / (1.5 if letter == 'm' else 1))
                    body += para(run(letter * count, fonts + f'<w:sz w:val="{size}"/><w:w w:val="{scale}"/>'))
            yield f's1-{tag}-{size}', package(body)


def hidden_before_table_cases():
    p, whole = marked, hidden_paragraph
    lead, tail = para('Lead paragraph.'), para(words(40))
    table = fixed_table(p('Cell one'), p('Cell two'))
    spaced = '<w:spacing w:before="100" w:after="300"/>'
    documents = {
        'before100-after300': lead + p('Hidden mark before table. ', spaced, True) + table,
        'visible-after300': lead + p('Visible mark before table. ', spaced) + table,
        'line360': lead + p('Hidden mark before table. ', line_spacing(480, 'auto'), True) + table,
        'two-then-table': lead + p('First hidden. ', spaced, True)
        + p('Second hidden. ', RIGHT + '<w:spacing w:before="500" w:after="200"/>', True) + table,
        'whole-first': whole(SPACED) + table,
        'whole-two': lead + whole(SPACED) + whole('') + table,
        'empty-hidden': lead + p('', SPACED, True) + table,
        'text-then-whole': lead + p('Text hidden mark. ', spaced, True) + whole(SPACED) + table,
        'whole-then-text': lead + whole(SPACED) + p('Text hidden mark. ', spaced, True) + table,
        'between-tables': lead + table + p('Between tables hidden mark. ', spaced, True) + table,
        'whole-between-tables': lead + table + whole('') + table,
    }
    for name, body in documents.items():
        yield f'probe-h1-{name}', package(body + tail)


def separator_cases():
    """A page of exact 10pt lines whose first line grows by half a point a
    step, to find the height the footnote separator takes."""
    small = '<w:sz w:val="16"/>'

    def exact(line):
        return f'<w:pPr><w:spacing w:before="0" w:after="0" w:line="{line}" w:lineRule="exact"/></w:pPr>'

    def document(step, listed=True, present=True, mark='', normal='', styles=None):
        body = (f'<w:p>{exact(200 + 10 * step)}<w:r><w:rPr>{small}</w:rPr><w:t>Ref</w:t></w:r>'
                f'<w:r><w:rPr>{small}{SUPERSCRIPT}</w:rPr><w:footnoteReference w:id="2"/></w:r></w:p>')
        body += ''.join(f'<w:p>{exact(200)}<w:r><w:rPr>{small}</w:rPr><w:t>L{index:02d}</w:t></w:r></w:p>' for index in range(75))
        note = (f'<w:footnote w:id="2"><w:p>{exact(200)}<w:r><w:rPr>{small}{SUPERSCRIPT}</w:rPr><w:footnoteRef/></w:r>'
                + run(' Note', small) + '</w:p></w:footnote>')
        parts = package(body, notes={'footnotes': note})
        story = parts['word/footnotes.xml']
        start, end = story.index('<w:footnote w:type'), story.index('<w:footnote w:id="2"')
        separators = story[start:end]
        if mark:
            separators = separators.replace('<w:p><w:r><w:separator/>', f'<w:p><w:pPr></w:pPr><w:r><w:rPr>{mark}</w:rPr><w:separator/>')
        parts['word/footnotes.xml'] = story[:start] + (separators if present else '') + story[end:]
        assert LISTED in parts['word/settings.xml']
        if not listed:
            parts['word/settings.xml'] = parts['word/settings.xml'].replace(LISTED, '')
        parts['word/styles.xml'] = parts['word/styles.xml'].replace(NORMAL, NORMAL + normal)
        if styles:
            assert styles[0] in parts['word/styles.xml']
            parts['word/styles.xml'] = parts['word/styles.xml'].replace(*styles)
        return parts

    large = '<w:sz w:val="40"/>'
    absent = dict(listed=False, present=False)
    defaults = '<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>'
    documents = {
        'A-listed': {},
        'B-unlisted': dict(listed=False),
        'Bbig-unlisted-sz40': dict(listed=False, mark=large),
        'Abig-listed-sz40': dict(mark=large),
        'C-absent': absent,
        'D-absent-normal-sa-line': dict(absent, normal='<w:pPr><w:spacing w:after="200" w:line="360" w:lineRule="auto"/></w:pPr>'),
        'E-absent-default-sa-line': dict(absent, styles=(defaults, defaults.replace('w:after="0" w:line="240"', 'w:after="200" w:line="360"'))),
        'F-absent-normal-sz40': dict(absent, normal=f'<w:rPr>{large}</w:rPr>'),
        'G-absent-default-sz40': dict(absent, styles=('<w:sz w:val="24"/>', large)),
        'H-absent-normal-arial': dict(absent, normal=f'<w:rPr>{ARIAL}{large}</w:rPr>'),
        'I-absent-normal-sb': dict(absent, normal='<w:pPr><w:spacing w:before="200"/></w:pPr>'),
    }
    for name, options in documents.items():
        for step in range(20):
            yield f'sep-{name}-k{step:02d}', document(step, **options)


def ordinal_language_cases():
    def document(**options):
        return ordinal(indent=2880, east_asia='en-US', **options)

    for language in ('fr-FR', 'de-DE', 'es-ES', 'it-IT', 'nl-NL', 'fr-CA', 'de-AT', 'pt-BR', 'sv-SE', 'ru-RU'):
        yield f'ord-default-{language}', document(defaults=language)
    yield 'ord-default-fr-100', document(defaults='fr-FR', start=99, count=6)
    yield 'ord-default-de-100', document(defaults='de-DE', start=99, count=6)
    yield 'ord-default-fr-level-en', document(defaults='fr-FR', level='en-US', count=5)
    yield 'ord-default-en-level-fr', document(level='fr-FR', count=5)
    yield 'ord-default-en-level-de', document(level='de-DE', count=5)
    yield 'ord-default-en-mark-fr', document(mark='fr-FR', count=5)
    yield 'ord-default-en-run-fr', document(item='fr-FR', count=5)
    yield 'ord-default-en-normal-fr', document(normal='fr-FR', count=5)
    yield 'ord-default-fr-normal-en', document(defaults='fr-FR', normal='en-US', count=5)
    yield 'ord-default-jaonly-eastasia', document(count=5)
    yield 'ord-fr-text-suffix', document(defaults='fr-FR', count=5, text='%1)')
    for numbers in ('cardinalText', 'ordinalText'):
        yield f'ord-{numbers}-level-en', document(numbers=numbers, level='en-US', start=19, count=5)
        yield f'ord-{numbers}-default-en-gb', document(numbers=numbers, defaults='en-GB', start=99, count=5)
        yield f'ord-{numbers}-default-en-1', document(numbers=numbers)
        yield f'ord-{numbers}-default-en-big', document(numbers=numbers, start=998, count=6)
        yield f'ord-{numbers}-default-fr', document(numbers=numbers, defaults='fr-FR', start=19, count=5)
        yield f'ord-{numbers}-default-de', document(numbers=numbers, defaults='de-DE', start=19, count=5)
        yield f'ord-{numbers}-no-lang', document(numbers=numbers, defaults=None, start=19, count=5)
        yield f'ord-{numbers}-level-ja', document(numbers=numbers, level='ja-JP', start=19, count=5)
        yield f'ord-{numbers}-en-text', document(numbers=numbers, start=19, count=5, text='Chapter %1.')


def last_line_cases():
    """The right indent steps across the width of the second line in fifths
    of a point, where that line is the last of its paragraph or not."""
    width = measure('times', 12)
    omegas = ' omega omega omega omega'
    for word in ('a', 'xi', 'rho'):
        for tail, label in ((omegas, 'last'), (omegas + ' theta theta theta theta theta theta', 'mid'),
                            (' omega omega omegaomega', 'last3sp'), (' omegaomegaomegaomega', 'last1sp')):
            second = word + (omegas if label == 'mid' else tail)
            body = ''
            for index in range(22):
                available = round((width(second) - (-0.3 + index * 0.2)) * 20)
                body += para(run(words(6, 6) + ' ' + word + tail), BOTH + f'<w:ind w:right="{9360 - available}"/>')
            yield f'last-{label}-{word}', package(body)


def body_tab_cases():
    def document(kind, texts, extra='', positions=(9360, 9300, 9200, 9100, 9000, 8900, 8800, 8600, 9500, 9800)):
        return package(''.join(
            para(run('left') + TAB + run(text), tabs((kind, position)) + extra) for position in positions for text in texts))

    yield 'dec-body', document('decimal', ('12.50', '1234.5678', '7', '3.14159265'))
    yield 'dec-body-right-ind', document('decimal', ('12.50', '1234.5678'), '<w:ind w:right="720"/>', (8640, 8600, 8500, 8300, 8000, 8900))
    yield 'center-body', document('center', ('centre', 'a much longer centred text'))
    yield 'right-body', document('right', ('right',), positions=(9360, 9300, 9500, 9800))
    yield 'dec-body-jc-center', document('decimal', ('12.50',), CENTER)
    yield 'dec-body-then-text', document(
        'decimal', ('12.50 and more words follow the number here',), positions=(9360, 9200, 9000, 8000, 7000, 6000))


def half_width_grid_cases():
    """Which property halves the character space that a grid of lines and
    characters adds to half-width text?"""
    mode = '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
    east_asian, balanced = '<w:useFELayout/>', '<w:balanceSingleByteDoubleByteWidth/>'
    every = ('<w:spaceForUL/>' + balanced + '<w:doNotLeaveBackslashAlone/><w:ulTrailSpace/><w:doNotExpandShiftReturn/>'
             '<w:adjustLineHeightInTable/>' + east_asian)
    control = '<w:characterSpacingControl w:val="compressPunctuation"/>'

    def settings(flags='', extra=''):
        return f'<w:defaultTabStop w:val="720"/>{extra}<w:compat>{flags}{mode}</w:compat>'

    def body(properties=''):
        text = 'Article1 iiiiiiii MMMMMMMM'
        return (para(run(text, properties)) + para(run(text, ARIAL + properties))
                + para(run('\u3042\u3044\u3046abc\u3048\u304a 123', '<w:rFonts w:eastAsia="MS Mincho"/>' + properties)))

    for space in (2048, 12288):
        def document(properties='', **options):
            return package(body(properties), grid('linesAndChars', 360, f' w:charSpace="{space}"'), **options)

        yield f'word-windows-probe-hw-{space}-base', document()
        yield f'word-windows-probe-hw-{space}-spacing', document('<w:spacing w:val="-20"/>')
        yield f'word-windows-probe-hw-{space}-fe', document(settings=settings(east_asian))
        yield f'word-windows-probe-hw-{space}-bal', document(settings=settings(balanced))
        yield f'word-windows-probe-hw-{space}-ja', japanese(document())
        yield f'word-windows-probe-hw-{space}-ja-fe', japanese(document(settings=settings(east_asian)))
        yield f'word-windows-probe-hw-{space}-ja-bal', japanese(document(settings=settings(balanced)))
        yield f'word-windows-probe-hw-{space}-ja-all', japanese(document(settings=settings(every, control)))
        yield f'word-windows-probe-hw-{space}-csc', document(settings=settings('', control))


class Captured(dict):
    """Parts of a document that was captured before its archive had a fixed
    entry time. `times` holds the time of each entry of that capture."""

    def __init__(self, parts, times):
        super().__init__(parts)
        self.times = times


def bare_note_cases(label, fillers, kinds, widow, time):
    """Documents without a styles part: `fillers` lines, a paragraph that
    refers to a footnote, and ten lines. `time` gives the entry time of the
    capture from the number of entries written before."""
    shapes = {'n2': (1, 0, 2), 'n4': (1, 0, 4), 'nowidow-n4': (1, 0, 4), 'b4r1': (4, 1, 2), 'b5r4': (5, 4, 2)}
    declaration = '<?xml version="1.0" encoding="UTF-8"?>'
    mark = f'</w:r><w:r>{SUP}<w:footnoteReference w:id="2"/></w:r><w:r>'
    overrides = (('document', 'document.main'), ('footnotes', 'footnotes'), ('settings', 'settings'))

    def line(text):
        return f'<w:p><w:r><w:t>{text}</w:t></w:r></w:p>'

    def broken(index, count):
        return '<w:br/>' if index + 1 < count else ''

    written = 0
    for count in fillers:
        for kind in kinds:
            body_lines, reference_line, note_lines = shapes[kind]
            properties = f'<w:pPr>{NO_WIDOW}</w:pPr>' if kind.startswith('nowidow') else widow
            runs = ''.join(
                f'<w:r><w:t>Reference line {index}</w:t>{mark if index == reference_line else ""}{broken(index, body_lines)}</w:r>'
                for index in range(body_lines))
            note = ''.join(
                f'<w:r><w:t xml:space="preserve"> Note line {index}</w:t>{broken(index, note_lines)}</w:r>' for index in range(note_lines))
            full = package(
                ''.join(line(f'Filler {index}') for index in range(count)) + f'<w:p>{properties}{runs}</w:p>'
                + ''.join(line(f'After {index}') for index in range(10)),
                notes={'footnotes': f'<w:footnote w:id="2"><w:p>{properties}<w:r>{SUP}<w:footnoteRef/></w:r>{note}</w:p></w:footnote>'})
            parts = {
                '[Content_Types].xml': full['[Content_Types].xml'].partition('<Override')[0] + ''.join(
                    f'<Override PartName="/word/{part}.xml" ContentType="{CONTENT}{content}+xml"/>' for part, content in overrides)
                + '</Types>',
                '_rels/.rels': full['_rels/.rels'],
                'word/_rels/document.xml.rels': full['_rels/.rels'].partition('<Relationship ')[0] + ''.join(
                    f'<Relationship Id="rId{part.title()}" Type="{REL}{part}" Target="{part}.xml"/>' for part, _ in overrides[1:])
                + '</Relationships>',
                'word/document.xml': full['word/document.xml'],
                'word/footnotes.xml': full['word/footnotes.xml'],
                'word/settings.xml': full['word/settings.xml'].replace(LISTED, '').replace(f'xmlns:w="{W}"', f'xmlns:w="{W}" xmlns:r="{R}"'),
            }
            yield f'{label}-{kind}-f{count}', Captured(
                {name: declaration + data for name, data in parts.items()}, [time(written + index) for index in range(len(parts))])
            written += len(parts)


def bare_cases():
    return bare_note_cases('bare', range(27, 38), ('n2', 'n4', 'nowidow-n4', 'b4r1', 'b5r4'), '', lambda written: (2026, 12, 19, 23, 11, 6))


def bare_widow_control_cases():
    # The clock passed a second of two after 176 entries of this capture.
    return bare_note_cases('bareon', range(28, 37), ('n2', 'n4', 'b4r1', 'b5r4'), '<w:pPr><w:widowControl/></w:pPr>',
                           lambda written: (2026, 12, 19, 23, 14, 58) if written < 176 else (2026, 12, 19, 23, 15, 0))


# --- wave 3: paragraph properties in schema order

EVEN_ODD = '<w:defaultTabStop w:val="720"/><w:evenAndOddHeaders/>'
PPR_ORDER = ('style', 'keep_next', 'num', 'borders', 'shading', 'tabs', 'spacing', 'ind', 'contextual', 'jc')


def ppr(**parts):
    """Paragraph properties in schema order."""
    assert set(parts) <= set(PPR_ORDER), parts
    return ''.join(parts.get(key, '') for key in PPR_ORDER)


def text(label, count=0, seed=0):
    return f'{label} {words(count, seed)}' if count else label


def spacing(**values):
    return '<w:spacing ' + ' '.join(f'w:{key}="{value}"' for key, value in values.items()) + '/>'


def ind(**values):
    return '<w:ind ' + ' '.join(f'w:{key}="{value}"' for key, value in values.items()) + '/>'


def jc(value):
    return f'<w:jc w:val="{value}"/>'

# --- wave 3: table geometry

def edges(size=4, sides=('top', 'left', 'bottom', 'right', 'insideH', 'insideV')):
    return ''.join(f'<w:{side} w:val="single" w:sz="{size}" w:space="0" w:color="000000"/>' for side in sides)


BORDERS = f'<w:tblBorders>{edges()}</w:tblBorders>'
FIXED = '<w:tblLayout w:type="fixed"/>'
AUTO_WIDTH = '<w:tblW w:w="0" w:type="auto"/>'


def tbl(rows, widths, *, width=AUTO_WIDTH, align='', cell_spacing='', indent='', borders=BORDERS, layout=FIXED,
        cell_margins=''):
    columns = ''.join(f'<w:gridCol w:w="{column}"/>' for column in widths)
    return (f'<w:tbl><w:tblPr>{width}{align}{cell_spacing}{indent}{borders}{layout}{cell_margins}</w:tblPr>'
            f'<w:tblGrid>{columns}</w:tblGrid>{rows}</w:tbl>')


def tc(content, width, properties='', kind='dxa'):
    if not content.startswith('<'):
        content = para(content)
    return f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="{kind}"/>{properties}</w:tcPr>{content}</w:tc>'


def tr(cells, properties=''):
    properties = f'<w:trPr>{properties}</w:trPr>' if properties else ''
    return f'<w:tr>{properties}{cells}</w:tr>'


COUNTS = ((2, 9, 5), (7, 1, 12), (4, 4, 16))


def cell_text(row, column):
    return text(f'R{row}C{column}', COUNTS[row][column], row * 3 + column)


def rows3(widths=(3120, 3120, 3120), cell=lambda row, column: '', row=lambda index: '', kind='dxa', content=cell_text):
    return ''.join(
        tr(''.join(tc(content(r, c), widths[c], cell(r, c), kind) for c in range(3)), row(r)) for r in range(3))


def around(table, before='Before the table', after='After the table'):
    return para(text(before, 10)) + table + para(text(after, 10, 5))


def margin(top, left, bottom, right, tag):
    return (f'<w:{tag}><w:top w:w="{top}" w:type="dxa"/><w:left w:w="{left}" w:type="dxa"/>'
            f'<w:bottom w:w="{bottom}" w:type="dxa"/><w:right w:w="{right}" w:type="dxa"/></w:{tag}>')


def height(value, rule):
    return f'<w:trHeight w:val="{value}" w:hRule="{rule}"/>'


def valign(value):
    return f'<w:vAlign w:val="{value}"/>'


def table_geometry_cases():
    thirds = (3120, 3120, 3120)
    yield 'base', package(around(tbl(rows3(), thirds)))
    yield 'no-borders', package(around(tbl(rows3(), thirds, borders='')))
    yield 'thick-borders', package(around(tbl(rows3(), thirds, borders=f'<w:tblBorders>{edges(24)}</w:tblBorders>')))
    yield 'cellmar-table', package(around(tbl(rows3(), thirds, cell_margins=margin(100, 300, 200, 400, 'tblCellMar'))))
    yield 'cellmar-zero', package(around(tbl(rows3(), thirds, cell_margins=margin(0, 0, 0, 0, 'tblCellMar'))))
    one = lambda r, c: margin(200, 500, 300, 100, 'tcMar') if (r, c) == (1, 1) else ''
    yield 'cellmar-cell', package(around(tbl(rows3(cell=one), thirds)))
    yield 'ind-720', package(around(tbl(rows3(), thirds, indent='<w:tblInd w:w="720" w:type="dxa"/>')))
    yield 'ind-negative-360', package(around(tbl(rows3(), thirds, indent='<w:tblInd w:w="-360" w:type="dxa"/>')))
    yield 'cell-spacing-60', package(around(tbl(rows3(), thirds, cell_spacing='<w:tblCellSpacing w:w="60" w:type="dxa"/>')))
    narrow = (2000, 2000, 2000)
    for align in ('center', 'right'):
        yield f'jc-{align}', package(around(tbl(rows3(narrow), narrow, align=jc(align))))
    yield 'autofit-auto', package(around(tbl(rows3((0, 0, 0), kind='auto'), thirds, layout='')))
    yield 'autofit-pct-50', package(around(tbl(rows3((1666, 1667, 1667), kind='pct'), thirds,
                                               width='<w:tblW w:w="2500" w:type="pct"/>', layout='')))
    yield 'fixed-pct-50', package(around(tbl(rows3(), thirds, width='<w:tblW w:w="2500" w:type="pct"/>')))
    long_word = lambda r, c: 'Incomprehensibilities' + str(r) if c == 0 else cell_text(r, c)
    yield 'autofit-dxa-long-word', package(around(tbl(rows3((1500, 3000, 1500), content=long_word), (1500, 3000, 1500),
                                                      layout='')))
    yield 'autofit-dxa-short', package(around(tbl(rows3((1500, 3000, 1500), content=lambda r, c: f'R{r}C{c}'),
                                                  (1500, 3000, 1500), layout='')))
    yield 'fixed-width-mismatch', package(around(tbl(rows3((1500, 3000, 1500)), thirds)))
    span = lambda count: f'<w:gridSpan w:val="{count}"/>'
    rows = (tr(tc(text('Span two', 14), 6240, span(2)) + tc(text('Single', 5, 2), 3120))
            + tr(tc(text('Single', 5, 4), 3120) + tc(text('Span two right', 14, 6), 6240, span(2)))
            + tr(tc(text('Span three', 30, 8), 9360, span(3)))
            + tr(''.join(tc(cell_text(2, c), 3120) for c in range(3))))
    yield 'grid-span', package(around(tbl(rows, thirds)))

    def merged(r, c):
        if c == 0:
            return '<w:vMerge w:val="restart"/>' if r == 0 else '<w:vMerge/>'
        if c == 2 and r:
            return '<w:vMerge w:val="restart"/>' if r == 1 else '<w:vMerge/>'
        return ''

    def merged_text(r, c):
        if c == 0:
            return text('Merged three rows', 22) if r == 0 else '<w:p/>'
        if c == 2 and r == 2:
            return '<w:p/>'
        return cell_text(r, c)

    yield 'vertical-merge', package(around(tbl(rows3(cell=merged, content=merged_text), thirds)))
    centered = lambda r, c: merged(r, c) + (valign('center') if c != 1 else '')
    short = lambda r, c: ('Merged centre' if r == 0 else '<w:p/>') if c == 0 else merged_text(r, c)
    yield 'vertical-merge-center', package(around(tbl(rows3(cell=centered, content=short), thirds)))
    align = lambda r, c: valign(('top', 'center', 'bottom')[c])
    tall = lambda r: height(1200, 'atLeast') if r < 2 else height(1000, 'exact')
    yield 'valign', package(around(tbl(rows3(cell=align, row=tall), thirds)))
    heights = ((600, 'atLeast'), (300, 'atLeast'), (600, 'exact'), (400, 'exact'), (240, 'exact'))
    rows = ''.join(tr(''.join(tc(text(f'H{r}C{c} {value} {rule}', (0, 9, 3)[c], r + c), 3120) for c in range(3)),
                      height(value, rule)) for r, (value, rule) in enumerate(heights))
    yield 'row-heights', package(around(tbl(rows + rows3(), thirds)))
    # Follow-ups: which side of one cell's margin the whole row takes, a full
    # width percentage, and the width left for text in a cell after a span.
    for name, sides in (('top', (200, 0, 0, 0)), ('bottom', (0, 0, 300, 0)), ('left-right', (0, 500, 0, 100))):
        only = lambda r, c, sides=sides: margin(*sides, 'tcMar') if (r, c) == (1, 1) else ''
        yield f'cellmar-cell-{name}', package(around(tbl(rows3(cell=only), thirds)))
    yield 'fixed-pct-100', package(around(tbl(rows3(), thirds, width='<w:tblW w:w="5000" w:type="pct"/>')))
    fit = 'Single gamma kappa rho omega'
    rows = (tr(tc('Plain', 3120) + tc('Plain', 3120) + tc(fit, 3120))
            + tr(tc('Span two', 6240, span(2)) + tc(fit, 3120))
            + tr(tc(fit, 3120) + tc('Span two', 6240, span(2)))
            + tr(tc(fit, 3120) + tc(fit, 3120) + tc(fit, 3120)))
    yield 'cell-fit-after-span', package(around(tbl(rows, thirds)))
    # One unbreakable word per row, 0.336 pt wider each time (l is 3.336 pt
    # wide and the full stop 3 pt), to find the width a 156 pt cell leaves.
    steps = ''.join(tr(tc('l' * count + '.' * (48 - count), 3120) + tc(f'Step {count}', 3120) + tc('Plain', 3120))
                    for count in range(22, 37))
    yield 'cell-fit-steps', package(around(tbl(steps, thirds)))
    yield 'cell-fit-steps-no-borders', package(around(tbl(steps, thirds, borders='')))


# --- wave 3: paragraph borders and shading

def edge(side, size=4, space=1, kind='single'):
    return f'<w:{side} w:val="{kind}" w:sz="{size}" w:space="{space}" w:color="000000"/>'


def box(size=4, space=1, sides=('top', 'left', 'bottom', 'right'), kind='single', between=None):
    order = ('top', 'left', 'bottom', 'right')
    content = ''.join(edge(side, size, space, kind) for side in order if side in sides)
    if between is not None:
        content += edge('between', *between)
    return f'<w:pBdr>{content}</w:pBdr>'


def paragraph_border_cases():
    def sandwich(*properties, count=22):
        body = para(text('Lead paragraph', 22))
        for index, item in enumerate(properties):
            body += para(text(f'Bordered {index}', count, index), item) if item is not None else para(
                text(f'Plain {index}', count, index))
        return package(body + para(text('Tail paragraph', 22, 9)))

    yield 'box', sandwich(ppr(borders=box()))
    yield 'box-space-12', sandwich(ppr(borders=box(space=12)))
    for space in (0, 20):
        yield f'top-bottom-space-{space}', sandwich(ppr(borders=box(8, space, ('top', 'bottom'))))
        yield f'left-right-space-{space}', sandwich(ppr(borders=box(8, space, ('left', 'right'))))
    same = ppr(borders=box(8, 4))
    yield 'identical-run', sandwich(same, same, same, same)
    between = ppr(borders=box(8, 4, between=(8, 4)))
    yield 'identical-between', sandwich(between, between, between, between)
    indented = ppr(borders=box(8, 4), ind=ind(left=720))
    yield 'differing-indent', sandwich(same, same, indented, indented, same)
    yield 'differing-size', sandwich(same, same, ppr(borders=box(24, 4)), same)
    yield 'plain-between-boxes', sandwich(same, None, same, None, same)
    yield 'sizes', sandwich(*[item for size in (2, 8, 24, 48) for item in (ppr(borders=box(size, 1)), None)])
    yield 'styles', sandwich(*[item for kind, size in (('double', 6), ('double', 24), ('thinThickSmallGap', 24),
                                                         ('dashed', 8), ('triple', 12))
                               for item in (ppr(borders=box(size, 1, kind=kind)), None)])
    spaced = ppr(borders=box(8, 4), spacing=spacing(before=240, after=240))
    yield 'spacing-single', sandwich(spaced)
    yield 'spacing-run', sandwich(spaced, spaced, spaced)
    shade = '<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>'
    yield 'shading-indents', sandwich(
        ppr(shading=shade), ppr(shading=shade, ind=ind(left=720, right=720)),
        ppr(shading=shade, ind=ind(left=1440, hanging=720)), ppr(shading=shade, ind=ind(left=720, firstLine=720)),
        ppr(borders=box(8, 4), shading=shade, ind=ind(left=720, right=720)),
        ppr(shading=shade, spacing=spacing(before=240, after=240)))
    yield 'box-indents', sandwich(
        ppr(borders=box(8, 4), ind=ind(left=720, right=720)), None,
        ppr(borders=box(8, 4), ind=ind(left=1440, hanging=720)), None,
        ppr(borders=box(8, 4), ind=ind(left=720, firstLine=720)), None,
        ppr(borders=box(8, 4), ind=ind(left=-360, right=-360)))
    under = ppr(borders=box(12, 4, ('bottom',)))
    yield 'page-fill-bottom', package(''.join(para(f'Ruled {index:03d}', under) + para(f'Plain {index:03d}')
                                              for index in range(1, 51)))
    over = ppr(borders=box(12, 4, ('top',)))
    yield 'page-fill-top', package(''.join(para(f'Ruled {index:03d}', over) + para(f'Plain {index:03d}')
                                           for index in range(1, 51)))
    yield 'page-split-paragraph', package(lines(36) + para(text('Boxed long', 330), ppr(borders=box(8, 4)))
                                          + lines(3, 'After'))
    yield 'page-split-run', package(lines(20) + lines(50, 'Boxed', ppr(borders=box(8, 4))) + lines(3, 'After'))
    yield 'page-split-between', package(lines(20) + lines(50, 'Boxed', ppr(borders=box(8, 4, between=(8, 4))))
                                        + lines(3, 'After'))
    exact = ppr(borders=box(8, 4), spacing=spacing(line=240, lineRule='exact'))
    least = ppr(borders=box(8, 4), spacing=spacing(line=480, lineRule='atLeast'))
    double = ppr(borders=box(8, 4), spacing=spacing(line=480, lineRule='auto'))
    yield 'line-rules', sandwich(exact, None, least, None, double)
    cell = (para(text('Cell lead', 6)) + para(text('Cell boxed', 8, 2), ppr(borders=box(8, 4)))
            + para(text('Cell boxed again', 8, 4), ppr(borders=box(8, 4))) + para(text('Cell tail', 6, 6)))
    yield 'in-cell', package(around(tbl(tr(tc(cell, 4680) + tc(text('Neighbour', 20), 4680)), (4680, 4680))))
    # Follow-ups: where the bottom rule stops fitting, and compound line widths.
    ruled = ''.join(para(f'Ruled {index:03d}', under) + para(f'Plain {index:03d}') for index in range(1, 51))
    for bottom in (1410, 1420, 1430):
        yield f'page-fill-bottom-margin-{bottom}', package(ruled, section(margins=margins(bottom=bottom)))
    kinds = ('thickThinSmallGap', 'thinThickThinSmallGap', 'thinThickMediumGap', 'thickThinMediumGap',
             'thinThickThinMediumGap', 'thinThickLargeGap', 'thickThinLargeGap', 'thinThickThinLargeGap', 'wave',
             'doubleWave', 'dotted', 'dotDash', 'threeDEmboss', 'threeDEngrave', 'outset', 'inset', 'thick')
    for size in (6, 24):
        body = ''.join(para(f'{kind} {size}', ppr(borders=box(size, 1, kind=kind))) + para(f'Plain after {kind}')
                       for kind in kinds)
        yield f'styles-compound-{size}', package(para('Lead paragraph') + body)


# --- wave 3: list details

def lvl(index, fmt, label, *, start=1, restart=None, legal=False, suff=None, align='left', indent=None,
        stops='', properties=''):
    indent = ind(left=720 * (index + 1), hanging=360) if indent is None else indent
    restart = f'<w:lvlRestart w:val="{restart}"/>' if restart is not None else ''
    suff = f'<w:suff w:val="{suff}"/>' if suff else ''
    properties = f'<w:rPr>{properties}</w:rPr>' if properties else ''
    return (f'<w:lvl w:ilvl="{index}"><w:start w:val="{start}"/><w:numFmt w:val="{fmt}"/>{restart}'
            f'{"<w:isLgl/>" if legal else ""}{suff}<w:lvlText w:val="{label}"/><w:lvlJc w:val="{align}"/>'
            f'<w:pPr>{stops}{indent}</w:pPr>{properties}</w:lvl>')


def numbering(levels, nums='<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>'):
    return f'<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>{levels}</w:abstractNum>{nums}'


def num_pr(depth, number=1):
    return f'<w:numPr><w:ilvl w:val="{depth}"/><w:numId w:val="{number}"/></w:numPr>'


def items(order, count=18, **properties):
    return ''.join(para(text(f'Item {number} at level {depth}', count, number), ppr(num=num_pr(depth), **properties))
                   for number, depth in enumerate(order))


def listed(levels, order=(0, 1, 2, 2, 1, 0, 1, 1, 2, 0, 0, 1), **options):
    body = para(text('Before the list', 16)) + items(order, **options) + para(text('After the list', 16, 3))
    return package(body, numbering=numbering(levels))


def outline(**options):
    return ''.join(lvl(i, 'decimal', ''.join(f'%{n}.' for n in range(1, i + 2)), **options) for i in range(3))


def list_detail_cases():
    combined = (lvl(0, 'decimal', '%1', indent=ind(left=720, hanging=720))
                + lvl(1, 'lowerLetter', '%1.%2', indent=ind(left=1440, hanging=720))
                + lvl(2, 'lowerRoman', '%1.%2(%3)', indent=ind(left=2160, hanging=720))
                + lvl(3, 'upperLetter', '%1.%2(%3)%4:', indent=ind(left=3240, hanging=1080)))
    yield 'combined-four-levels', listed(combined, (0, 1, 2, 3, 3, 2, 1, 2, 3, 0, 1, 2, 3))
    stops = ''.join(lvl(i, 'decimal', ''.join(f'%{n}.' for n in range(1, i + 2)),
                        stops=f'<w:tabs><w:tab w:val="num" w:pos="{720 * i + 1440}"/></w:tabs>',
                        indent=ind(left=720 * i + 720, hanging=360)) for i in range(3))
    yield 'number-tab-stop', listed(stops)
    wide = (lvl(0, 'decimal', 'Chapter %1.') + lvl(1, 'decimal', 'Section %1.%2.') + lvl(2, 'decimal', 'Clause %1.%2.%3.'))
    yield 'tab-past-hanging', listed(wide)
    yield 'jc-center', listed(outline(align='center'))
    yield 'jc-center-wide-hanging', listed(''.join(
        lvl(i, 'upperRoman', '%{}.'.format(i + 1), align='center', start=7, indent=ind(left=1440 * (i + 1), hanging=720))
        for i in range(3)))
    yield 'jc-right-space', listed(outline(align='right', suff='space'))
    yield 'jc-right-nothing', listed(outline(align='right', suff='nothing'))
    yield 'jc-center-space', listed(outline(align='center', suff='space'))
    yield 'first-line', listed(''.join(
        lvl(i, 'decimal', '%{}.'.format(i + 1), indent=ind(left=360 * i, firstLine=360)) for i in range(3)))
    yield 'first-line-space', listed(''.join(
        lvl(i, 'decimal', '%{}.'.format(i + 1), suff='space', indent=ind(left=360 * i, firstLine=360)) for i in range(3)))
    yield 'hanging-zero', listed(''.join(
        lvl(i, 'decimal', '%{}.'.format(i + 1), indent=ind(left=720 * (i + 1), hanging=0)) for i in range(3)))
    restart = (lvl(0, 'decimal', '%1.') + lvl(1, 'lowerLetter', '%2)') + lvl(2, 'lowerRoman', '%3.', restart=1))
    yield 'restart-after-level-1', listed(restart, (0, 1, 2, 2, 1, 2, 2, 0, 1, 2, 1, 2))
    simple = lvl(0, 'decimal', '%1.') + lvl(1, 'lowerLetter', '%2)')

    def pair(second):
        body = para(text('Before the lists', 16))
        for index, (number, depth) in enumerate(((1, 0), (1, 0), (1, 1), (2, 0), (2, 0), (2, 1), (1, 0), (1, 1), (2, 0))):
            body += para(text(f'Item {index} of list {number}', 14, index), ppr(num=num_pr(depth, number)))
        nums = ('<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>'
                f'<w:num w:numId="2"><w:abstractNumId w:val="0"/>{second}</w:num>')
        return package(body, numbering=numbering(simple, nums))

    yield 'shared-abstract', pair('')
    yield 'start-override', pair('<w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride>')
    yield 'level-override', pair('<w:lvlOverride w:ilvl="0">' + lvl(0, 'upperRoman', '(%1)', start=3,
                                                                     indent=ind(left=1440, hanging=720))
                                 + '</w:lvlOverride>')
    legal = (lvl(0, 'upperLetter', '%1.') + lvl(1, 'lowerRoman', '%1.%2', indent=ind(left=1440, hanging=720))
             + lvl(2, 'decimal', '%1-%2-%3', legal=True, indent=ind(left=2160, hanging=720)))
    yield 'legal-mixed', listed(legal)
    direct = para(text('Before the list', 16))
    for index, indent in enumerate((ind(left=2000, hanging=1000), ind(left=2000, firstLine=500), ind(left=0, hanging=0),
                                    ind(left=1000), ind(hanging=720), ind(firstLine=0))):
        direct += para(text(f'Direct {index}', 22, index), ppr(num=num_pr(index % 2), ind=indent))
    yield 'direct-indent', package(direct, numbering=numbering(outline()))
    yield 'label-font', listed(outline(properties=ARIAL + '<w:b/><w:sz w:val="36"/>'))
    yield 'label-small-courier', listed(outline(properties=COURIER + '<w:sz w:val="16"/>'))
    yield 'justified', listed(outline(), count=30, jc=jc('both'))
    long = (lvl(0, 'upperLetter', '%1.', start=25) + lvl(1, 'lowerRoman', '%2.', start=36, align='right',
                                                           indent=ind(left=1440, hanging=180))
            + lvl(2, 'decimalZero', '%3.', start=8))
    yield 'long-numbers', listed(long, (0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2))
    yield 'skipped-levels', listed(outline(), (2, 1, 0, 2, 2, 1, 0, 2))
    empty = (lvl(0, 'none', '') + lvl(1, 'none', '', suff='space') + lvl(2, 'none', '', suff='nothing'))
    yield 'empty-label', listed(empty)
    cell = items((0, 1, 2, 1, 0), 8)
    yield 'in-cell', package(around(tbl(tr(tc(cell, 4680) + tc(text('Neighbour', 20), 4680)), (4680, 4680))),
                             numbering=numbering(outline()))


# --- wave 3: paragraph spacing

STYLES = ''.join(
    f'<w:style w:type="paragraph" w:styleId="{name}"><w:name w:val="{title}"/><w:basedOn w:val="Normal"/>{extra}</w:style>'
    for name, title, extra in (
        ('StyleA', 'Style A', ''), ('StyleB', 'Style B', ''),
        ('ListParagraph', 'List Paragraph',
         '<w:pPr><w:spacing w:after="200"/><w:ind w:left="720"/><w:contextualSpacing/></w:pPr>')))
CONTEXTUAL = '<w:contextualSpacing/>'


def style(name):
    return f'<w:pStyle w:val="{name}"/>'


def paragraph_spacing_cases():
    gap = spacing(before=120, after=360)

    def sequence(flags, extra=lambda index: {}):
        return ''.join(
            para(text(f'{"Contextual" if flag else "Plain"} {index}', 8, index),
                 ppr(spacing=gap, contextual=CONTEXTUAL if flag else '', **extra(index)))
            for index, flag in enumerate(flags))

    yield 'contextual-direct', package(sequence((0, 1, 1, 1, 0, 1, 0, 0, 1, 1)))
    yield 'contextual-one-sided', package(sequence((1, 0, 0, 1, 0, 1, 0, 0, 0, 1, 1, 0)))
    names = ('StyleA', 'StyleA', 'StyleB', 'StyleB', 'StyleA', None, None, 'StyleB', 'StyleA', 'StyleA')
    yield 'contextual-styles', package(
        sequence((1,) * 10, lambda index: {'style': style(names[index])} if names[index] else {}), styles=STYLES)
    cells = (tc(sequence((1, 1, 1)), 4680) + tc(sequence((0, 0, 0)), 4680))
    yield 'contextual-cell', package(around(tbl(tr(cells), (4680, 4680))))
    bullets = numbering(lvl(0, 'decimal', '%1.') + lvl(1, 'bullet', '-'))
    body = (para(text('Before the list', 12), ppr(spacing=spacing(after=200)))
            + ''.join(para(text(f'Listed {index}', 14, index), ppr(style=style('ListParagraph'), num=num_pr(depth)))
                      for index, depth in enumerate((0, 0, 1, 1, 0)))
            + para(text('Unnumbered list paragraph', 14, 7), ppr(style=style('ListParagraph')))
            + para(text('After the list', 12, 3)))
    yield 'contextual-list', package(body, numbering=bullets, styles=STYLES)
    auto = spacing(before=0, beforeAutospacing=1, after=0, afterAutospacing=1)
    body = ''.join(para(text(f'{"Contextual" if flag else "Plain"} auto {index}', 8, index),
                        ppr(spacing=auto, contextual=CONTEXTUAL if flag else ''))
                   for index, flag in enumerate((0, 1, 1, 1, 0, 0)))
    yield 'contextual-autospacing', package(body)

    def spaced(label, before=0, after=0):
        return para(label, ppr(spacing=spacing(before=before, after=after)))

    rows = (tr(tc('No spacing', 3120) + tc(spaced('Before 240', 240), 3120) + tc(spaced('After 240', 0, 240), 3120))
            + tr(tc(spaced('Both 240', 240, 240), 3120)
                 + tc(spaced('First 120/120', 120, 120) + spaced('Second 120/120', 120, 120), 3120)
                 + tc(spaced('First 0/480', 0, 480) + spaced('Second 480/0', 480, 0), 3120))
            + tr(tc(spaced('First 480/0', 480) + para('Second plain'), 3120)
                 + tc(para('First plain') + spaced('Second 0/480', 0, 480), 3120)
                 + tc(spaced('Only 600/600', 600, 600), 3120)))
    yield 'cell-first-last', package(around(tbl(rows, (3120, 3120, 3120))))
    yield 'cell-first-last-no-borders', package(around(tbl(rows, (3120, 3120, 3120), borders='')))

    def automatic(label, before=1, after=1):
        return para(label, ppr(spacing=spacing(before=0, beforeAutospacing=before, after=0, afterAutospacing=after)))

    rows = (tr(tc(automatic('Auto both'), 3120) + tc(automatic('Auto before', 1, 0), 3120)
               + tc(automatic('Auto after', 0, 1), 3120))
            + tr(tc(automatic('Auto first') + automatic('Auto second'), 3120)
                 + tc(automatic('Auto first') + para('Plain second'), 3120)
                 + tc(para('Plain first') + automatic('Auto second'), 3120)))
    body = (automatic('Body auto one') + automatic('Body auto two') + tbl(rows, (3120, 3120, 3120))
            + automatic('Body auto after table') + para('Body plain last'))
    yield 'cell-autospacing', package(body)
    body = (automatic(text('Auto before the list', 10))
            + ''.join(para(text(f'Auto listed {index}', 10, index), ppr(
                num=num_pr(depth), spacing=spacing(before=0, beforeAutospacing=1, after=0, afterAutospacing=1)))
                for index, depth in enumerate((0, 0, 1, 1, 0, 0)))
            + automatic(text('Auto after the list', 10, 4)) + para('Plain last'))
    yield 'autospacing-list', package(body, numbering=bullets)
    table = tbl(rows3(), (3120, 3120, 3120))
    yield 'around-table', package(spaced(text('After 360 before the table', 8), 0, 360) + table
                                  + spaced(text('Before 360 after the table', 8, 3), 360, 0) + table
                                  + table + spaced(text('Both 360', 8, 6), 360, 360) + table + para('Plain last'))
    units = (para(text('Plain first', 8))
             + para(text('Lines 100/50 with twips 60/60', 8, 1), ppr(spacing=spacing(
                 beforeLines=100, before=60, afterLines=50, after=60)))
             + para(text('Lines 150/0', 8, 2), ppr(spacing=spacing(beforeLines=150, before=0, afterLines=0, after=0)))
             + para(text('Lines 0/200', 8, 3), ppr(spacing=spacing(beforeLines=0, before=240, afterLines=200, after=0)))
             + para(text('Lines 100/100 without twips', 6, 4), ppr(spacing=spacing(beforeLines=100, afterLines=100)))
             + para(text('Plain last', 8, 5)))
    yield 'line-units', package(units)
    yield 'line-units-grid-360', package(units, section('<w:docGrid w:type="lines" w:linePitch="360"/>'))
    empty = (para('Plain first') + para('', ppr(spacing=spacing(before=240, after=240))) + para('After spaced empty')
             + para('', ppr(spacing=gap, contextual=CONTEXTUAL)) + para('', ppr(spacing=gap, contextual=CONTEXTUAL))
             + para('After two contextual empties', ppr(spacing=gap, contextual=CONTEXTUAL))
             + '<w:p><w:pPr><w:spacing w:before="240" w:after="240"/><w:rPr><w:sz w:val="48"/></w:rPr></w:pPr></w:p>'
             + para('After large empty'))
    yield 'empty-paragraphs', package(empty)
    yield 'contextual-page-top', package(lines(45) + sequence((1, 1, 1, 0, 1, 1)))
    borders = ''.join(para(text(f'Contextual boxed {index}', 8, index), ppr(
        borders=box(8, 4), spacing=gap, contextual=CONTEXTUAL)) for index in range(4))
    yield 'contextual-borders', package(para('Plain first') + borders + para('Plain last'))

    # Follow-ups: what a contextual paragraph compares itself with at the
    # edges of a cell, and tables that touch.
    def contextual(label, name=None, flag=True):
        return para(label, ppr(style=style(name) if name else '', spacing=spacing(before=240, after=240),
                               contextual=CONTEXTUAL if flag else ''))

    rows = (tr(tc(contextual('A contextual', 'StyleA'), 3120) + tc(contextual('A contextual too', 'StyleA'), 3120)
               + tc('Reference 0', 3120))
            + tr(tc(contextual('B contextual', 'StyleB'), 3120) + tc(contextual('Normal contextual'), 3120)
                 + tc('Reference 1', 3120))
            + tr(tc(contextual('A first of two', 'StyleA') + contextual('A second of two', 'StyleA'), 3120)
                 + tc(contextual('A not contextual', 'StyleA', False), 3120) + tc('Reference 2', 3120))
            + tr(tc(contextual('Normal first') + contextual('Normal second'), 3120)
                 + tc(contextual('Normal alone'), 3120) + tc('Reference 3', 3120)))
    yield 'contextual-cell-edges', package(around(tbl(rows, (3120, 3120, 3120))), styles=STYLES)
    yield 'contextual-cell-edges-styled-neighbours', package(
        para('Before the table in style A', ppr(style=style('StyleA'))) + tbl(rows, (3120, 3120, 3120))
        + para('After the table in style A', ppr(style=style('StyleA'))), styles=STYLES)
    other = tbl(rows3((2000, 2000, 2000)), (2000, 2000, 2000), indent='<w:tblInd w:w="720" w:type="dxa"/>')
    yield 'adjacent-tables-different', package(para('Before the tables') + table + other + table + para('After the tables'))
    yield 'adjacent-tables-no-borders', package(
        para('Before the tables') + tbl(rows3(), (3120, 3120, 3120), borders='') * 2 + para('After the tables'))


# --- wave 3: text boundaries

def text_boundary_cases():
    both = ppr(jc=jc('both'))

    def stepped(properties, tail=30):
        return ''.join(
            para(run(text(f'Step {count}', count, count)) + LINE_BREAK + run(text(f'after break {count}', tail, count + 2)),
                 properties) for count in range(9, 17))

    yield 'break-justified-steps', package(stepped(both))
    yield 'break-distribute-steps', package(stepped(ppr(jc=jc('distribute'))))
    yield 'break-justified-indents', package(stepped(ppr(ind=ind(left=720, right=720, firstLine=360), jc=jc('both'))))
    yield 'break-center-right', package(stepped(ppr(jc=jc('center')), 3) + stepped(ppr(jc=jc('right')), 3))
    body = (para(run(text('Space before break', 6) + ' ') + LINE_BREAK + run(text('next', 20, 2)), both)
            + para(run(text('Space after break', 6)) + LINE_BREAK + run(' ' + text('next', 20, 4)), both)
            + para(run(text('Two breaks', 6)) + LINE_BREAK + LINE_BREAK + run(text('next', 20, 6)), both)
            + para(run(text('Break ends paragraph', 20, 8)) + LINE_BREAK, both)
            + para(run(text('Break after full line', 26, 1)) + LINE_BREAK + run(text('tail', 4)), both)
            + para(run(text('Tab before break', 6)) + TAB + LINE_BREAK + run(text('next', 20, 3)), both)
            + para(text('Plain justified last', 30, 5), both))
    yield 'break-justified-spaces', package(body)
    cell = stepped(both, 12).replace('Step', 'Cell')
    yield 'break-justified-cell', package(around(tbl(tr(tc(cell, 6000) + tc(text('Neighbour', 12), 3360)), (6000, 3360))))

    def glued(count, seed=0, joiner='\u00a0'):
        return ' '.join(f'{words(1, seed + index)}{joiner}{words(1, seed + index + 3)}' for index in range(count))

    body = (para('Glued left ' + glued(22)) + para('Glued justified ' + glued(22, 1), both)
            + para('Glued distributed ' + glued(22, 2), ppr(jc=jc('distribute')))
            + para(run('Glued Arial ' + glued(22, 3), ARIAL), both)
            + para(run('Glued Courier ' + glued(16, 4), COURIER), both)
            + para('Glued centred ' + glued(22, 5), ppr(jc=jc('center'))))
    yield 'nbsp-justified', package(body)
    chain = lambda count, seed: '\u00a0'.join(words(1, seed + index) for index in range(count))
    body = (para('Chain ' + chain(40, 0)) + para('Lead words then ' + chain(30, 2) + ' tail words', both)
            + para(chain(12, 4) + ' ' + chain(12, 6) + ' ' + chain(12, 8), both)
            + para('Spaces\u00a0\u00a0\u00a0\u00a0three\u00a0\u00a0\u00a0\u00a0more ' + words(20, 3))
            + para('\u00a0\u00a0\u00a0\u00a0Leading glue ' + words(20, 5)) + para(words(13) + '\u00a0' * 30 + 'after glue'))
    yield 'nbsp-chains', package(body)
    body = ''
    for name, font in (('Times', ''), ('Arial', ARIAL), ('Courier', COURIER)):
        hard = f'{name} ' + ' '.join(f'non\u2011breaking\u2011{words(1, index)}' for index in range(14))
        body += para(run(hard, font)) + para(run(hard.replace(name, name + ' justified'), font), both)
        body += para(run(f'{name} element ', font) + ''.join(
            run(words(1, index), font) + f'<w:r>{"<w:rPr>" + font + "</w:rPr>" if font else ""}<w:noBreakHyphen/></w:r>'
            + run(words(1, index + 5) + ' ', font) for index in range(14)), both)
    yield 'no-break-hyphen-fonts', package(body)
    values = ('1.5', '123.456', '12', '1,000.25', 'abc', '(3.5)', '0.125 kg', '.75', '42.')
    decimal = ppr(tabs=tabs(('decimal', 1440)))

    def number_table(make, properties=decimal):
        rows = ''.join(tr(tc(f'Value {index}', 2340) + tc(make(value, properties), 3120)
                          + tc(make(value, ppr(tabs=tabs(('decimal', 2400)))), 3900))
                       for index, value in enumerate(values))
        return around(tbl(rows, (2340, 3120, 3900)))

    yield 'cell-decimal-no-tab', package(number_table(lambda value, properties: para(value, properties)))
    yield 'cell-decimal-with-tab', package(number_table(lambda value, properties: para(TAB + run(value), properties)))
    yield 'cell-decimal-right-aligned', package(number_table(
        lambda value, properties: para(value, properties.replace('</w:tabs>', '</w:tabs>' + jc('right')))))
    yield 'cell-decimal-centered', package(number_table(
        lambda value, properties: para(value, properties.replace('</w:tabs>', '</w:tabs>' + jc('center')))))
    yield 'cell-decimal-indent', package(number_table(
        lambda value, properties: para(value, properties.replace('</w:tabs>', '</w:tabs>' + ind(left=360)))))
    two = ppr(tabs=tabs(('left', 720), ('decimal', 2000)))
    yield 'cell-decimal-second-stop', package(number_table(lambda value, properties: para(value, two)))
    wide = ('123456789012.5', '1234567890123456789.25 and more words here', 'words before 12.5 words after',
            '1.23456789012345678901234567')
    rows = ''.join(tr(tc(f'Wide {index}', 2340) + tc(para(value, decimal), 3120)
                      + tc(para(value, ppr(tabs=tabs(('decimal', 300)))), 3900)) for index, value in enumerate(wide))
    yield 'cell-decimal-wide-text', package(around(tbl(rows, (2340, 3120, 3900))))
    stops = ppr(tabs=tabs(('left', 800), ('center', 2200), ('right', 3700)))
    rows = ''.join(tr(tc(para(run(f'L{index}') + TAB + run(words(1, index)) + TAB + run(words(1, index + 2)) + TAB
                              + run(str(10 ** index)), stops), 4000)
                      + tc(para(TAB + run(f'lead {index}') + TAB + run(words(2, index)), stops), 5360))
                   for index in range(5))
    yield 'cell-tabs', package(around(tbl(rows, (4000, 5360))))

    def leaders(leader, font=''):
        body = ''
        for index, (kind, position) in enumerate((('right', 9360), ('left', 4320), ('center', 4680), ('decimal', 6000),
                                                   ('right', 9000), ('left', 7000))):
            body += para(run(text(f'Entry {index}', index % 3 + 1, index)) + (
                f'<w:r><w:rPr>{font}</w:rPr><w:tab/></w:r>' if font else TAB) + run(f'{index * 37 + 5}.{index}'),
                         ppr(tabs=tabs((kind, position, leader))))
        body += para(run('Two') + TAB + run('leaders') + TAB + run('99'),
                     ppr(tabs=tabs(('left', 3000, leader), ('right', 9360, leader))))
        body += para(run(text('Wrapped entry', 14)) + TAB + run('123'), ppr(tabs=tabs(('right', 9360, leader))))
        return body

    for leader in ('dot', 'hyphen', 'underscore', 'middleDot', 'heavy', 'none'):
        yield f'leader-{leader.lower()}', package(leaders(leader))
    yield 'leader-dot-arial-tab', package(leaders('dot', ARIAL + '<w:sz w:val="32"/>'))
    yield 'leader-dot-courier-tab', package(leaders('dot', COURIER + '<w:b/>'))
    cell = ''.join(para(run(f'Cell entry {index}') + TAB + run(str(index * 11)), ppr(tabs=tabs(('right', 4400, 'dot'))))
                   for index in range(4))
    yield 'leader-dot-cell', package(around(tbl(tr(tc(cell, 4680) + tc(text('Neighbour', 12), 4680)), (4680, 4680))))
    yield 'leader-dot-default-tabs', package(''.join(
        para(run(f'Default {index}') + TAB + run('one') + TAB + run('two'), ppr(tabs=tabs(('left', position, 'dot'))))
        for index, position in enumerate((1440, 2000, 5000))))
    # Follow-ups: the origin and the pitch of leader characters, and a word
    # longer than the line in a justified paragraph.
    for leader in ('dot', 'hyphen', 'underscore'):
        yield f'leader-{leader}-margin-1470', package(leaders(leader), section(margins=margins(left=1470)))
    sized = ''
    for index, size in enumerate((16, 21, 24, 28, 40)):
        for label, leader in (('Dot', 'dot'), ('Hyphen', 'hyphen')):
            font = f'<w:sz w:val="{size}"/>'
            sized += para(run(f'{label} size {size / 2:g}', font) + f'<w:r><w:rPr>{font}</w:rPr><w:tab/></w:r>'
                          + run(str(index * 13 + 7), font), ppr(tabs=tabs(('right', 9360, leader))))
    yield 'leader-sizes', package(sized)
    yield 'unbreakable-justified', package(
        para('Lead words then ' + 'X' * 120 + ' tail words', both) + para(text('Plain justified', 30), both)
        + para('Y' * 150, both) + para(text('Plain justified last', 30, 4), both))
    yield 'nbsp-chain-justified', package(
        para(chain(40, 0), both) + para(text('Plain justified', 30), both)
        + para('Lead words then ' + chain(30, 2) + ' tail words') + para(text('Plain last', 30, 4)))


# --- wave 3: header and footer heights

def note(index, label):
    mark = '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>'
    return f'<w:footnote w:id="{index}">{para(mark + run(" " + label))}</w:footnote>'


def note_reference(index):
    return f'<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{index}"/></w:r>'


def noted(count=14, spread=40):
    body = ''.join(para(run(text(f'Paragraph {index}', 30, index)) + note_reference(index + 2)
                        + run(' ' + words(spread, index + 3))) for index in range(count))
    notes = {'footnotes': ''.join(note(index + 2, text(f'Note {index}', 16, index)) for index in range(count))}
    return body, notes


def furniture_cases():
    def stories(kind, first=None, odd=None, even=None):
        result, references = {}, ''
        for which, count in (('default', odd), ('even', even), ('first', first)):
            if count is None:
                continue
            key = f'{kind}{len(result) + 1}'
            label = {'default': 'Odd', 'even': 'Even', 'first': 'First'}[which] + ' ' + kind
            result[key] = (kind, lines(count, label) if count else '<w:p/>')
            references += reference(kind, key, which)
        return result, references

    def merge(*pairs):
        result, references = {}, ''
        for parts, refs in pairs:
            result.update(parts)
            references += refs
        return result, references

    body = lines(150)
    for kind in ('header', 'footer'):
        parts, refs = stories(kind, first=6, odd=1, even=10)
        yield f'{kind}-heights-first-odd-even', package(body, section('<w:titlePg/>', references=refs), stories=parts,
                                                         settings=EVEN_ODD)
        parts, refs = stories(kind, first=0, odd=8)
        yield f'{kind}-first-empty-default-tall', package(lines(80), section('<w:titlePg/>', references=refs), stories=parts)
        parts, refs = stories(kind, first=8)
        yield f'{kind}-first-tall-default-none', package(lines(80), section('<w:titlePg/>', references=refs), stories=parts)
        parts, refs = stories(kind, odd=8)
        yield f'{kind}-first-absent-default-tall', package(lines(80), section('<w:titlePg/>', references=refs), stories=parts)
        yield f'{kind}-even-absent-odd-tall', package(body, section(references=refs), stories=parts, settings=EVEN_ODD)
        parts, refs = stories(kind, odd=1, even=8)
        yield f'{kind}-odd-short-even-tall', package(body, section(references=refs), stories=parts, settings=EVEN_ODD)
    header, footer = stories('header', first=6, odd=1, even=10), stories('footer', first=3, odd=9, even=1)
    parts, refs = merge(header, footer)
    yield 'both-heights-first-odd-even', package(body, section('<w:titlePg/>', references=refs), stories=parts,
                                                 settings=EVEN_ODD)
    text_body, notes = noted()
    for kind in ('header', 'footer'):
        parts, refs = stories(kind, odd=8)
        yield f'{kind}-tall-footnotes', package(text_body, section(references=refs), stories=parts, notes=notes)
        parts, refs = stories(kind, first=8, odd=1)
        yield f'{kind}-first-tall-footnotes', package(text_body, section('<w:titlePg/>', references=refs), stories=parts,
                                                      notes=notes)
        parts, refs = stories(kind, odd=1, even=8)
        yield f'{kind}-even-tall-footnotes', package(text_body, section(references=refs), stories=parts, notes=notes,
                                                     settings=EVEN_ODD)
    parts, refs = merge(stories('header', odd=8), stories('footer', odd=8))
    yield 'both-tall-footnotes', package(text_body, section(references=refs), stories=parts, notes=notes)
    first = {'header1': ('header', lines(1, 'Section one header')), 'header2': ('header', lines(8, 'Section two header'))}
    body = (lines(60, 'First') + section_break(references=reference('header', 'header1')) + lines(60, 'Second'))
    yield 'section-header-heights', package(body, section(references=reference('header', 'header2')), stories=first)
    body = (lines(20, 'First') + section_break(references=reference('header', 'header1')) + lines(60, 'Second'))
    yield 'continuous-section-header-heights', package(
        body, section('<w:type w:val="continuous"/>', references=reference('header', 'header2')), stories=first)
    page = para(run('Page ') + field('PAGE'), ppr(jc=jc('center')))
    spaced = {'header1': ('header', para('First header with space after', ppr(spacing=spacing(after=1200)))),
              'header2': ('header', para('Default header')),
              'footer1': ('footer', para('First footer with space before', ppr(spacing=spacing(before=1200)))),
              'footer2': ('footer', page)}
    refs = (reference('header', 'header2') + reference('header', 'header1', 'first')
            + reference('footer', 'footer2') + reference('footer', 'footer1', 'first'))
    yield 'first-story-spacing', package(lines(100), section('<w:titlePg/>', references=refs), stories=spaced)


# --- round 3: character grids with indents and tabs, number words, East Asian languages, breaks in justified lines

EAST_ASIAN = '<w:rFonts w:eastAsia="MS Mincho"/>'
KANA = '\u3042\u3044\u3046\u3048\u304a'
LANGUAGE = '<w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/>'


def snapped_grid_cases():
    """Indents, alignment and tabs on a grid that snaps to characters."""
    def kana(content, properties=''):
        return para(run(content, EAST_ASIAN), properties)

    first_lines = (dict(firstLine=100), dict(firstLine=200), dict(firstLine=300), dict(firstLine=400),
                   dict(left=400, firstLine=200), dict(left=720, hanging=360), dict(left=720, hanging=200),
                   dict(left=300, firstLine=300), dict(left=253, firstLine=253), dict(left=520, hanging=520))
    aligned = ''
    for value in ('center', 'right', 'both', 'distribute'):
        align = jc(value)
        aligned += (para('centre text', align) + kana(KANA, align) + kana(KANA[:3] + ' abc ' + KANA[3:], align)
                    + para(text(value, 24), align) + kana(KANA * 12, align) + para('x', align) + kana('\u3042', align))
    tabbed = (para('tab\there\tand there') + para('a\tbb\tccc\tdddd', tabs(('left', 1000), ('center', 3000), ('right', 6000)))
              + kana('\u3042\t\u3044\u3046\tabc') + para('1.5\t22.75\tx', tabs(('decimal', 2000), ('left', 4100)))
              + ''.join(para('a\tb', tabs(('left', position))) for position in (130, 300, 500))
              + para('abcdefgh\tb', tabs(('left', 1100))) + para('\tlead') + para('\tlead', tabs(('left', 500)))
              + para('x\ty\tz', ind(left=400) + tabs(('left', 1000), ('left', 2000))))
    long = KANA * 12
    bodies = {
        'left': ''.join(para(text(f'L{value}', 24), ind(left=value))
                        for value in (60, 120, 200, 260, 300, 400, 520, 600, 720, 900)),
        'first': ''.join(para(text(f'F{index}', 24), ind(**values)) for index, values in enumerate(first_lines)),
        'right': ''.join(para(text(f'R{value}', 24), ind(right=value)) for value in (0, 60, 120, 200, 300, 400, 600, 720)),
        'jc': aligned,
        'tab': tabbed,
        'kana': (kana(long, ind(left=300)) + kana(long, ind(firstLine=200)) + kana(long, ind(right=300))
                 + kana('abc ' + long, ind(left=300)) + kana(KANA, ind(left=300)) + para('abc', ind(left=300))
                 + para('abc', ind(left=300, firstLine=300))),
    }
    for space in (0, 2048, 8192):
        for name, body in bodies.items():
            yield f'{name}-{space}', package(body, grid('snapToChars', 360, f' w:charSpace="{space}"'))


def mixed_width_grid_cases():
    """Half-width text between full-width characters on line and character grids."""
    mode = '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>'
    balanced = '<w:balanceSingleByteDoubleByteWidth/>'
    every = ('<w:spaceForUL/>' + balanced + '<w:doNotLeaveBackslashAlone/><w:ulTrailSpace/><w:doNotExpandShiftReturn/>'
             '<w:adjustLineHeightInTable/><w:useFELayout/>')
    control = '<w:characterSpacingControl w:val="compressPunctuation"/>'
    wide, tight, loose = '\u3042', spacing(val=-20), spacing(val=40)

    def settings(flags, extra=''):
        return f'<w:defaultTabStop w:val="720"/>{extra}<w:compat>{flags}{mode}</w:compat>'

    def between(half, count=10):
        return (wide + half) * count + wide

    rows = ((between('a'), ''), (between('1'), ''), (wide * 11, ''), ('a' * 20, ''), ('1' * 20, ''),
            (between('a', 6), '<w:sz w:val="48"/>'), (between('a'), tight), (between('a'), loose), (wide * 11, tight),
            ('a' * 20, tight), (between('1'), tight), (between('a'), ARIAL), (between('M.', 6), ''),
            (between('(a)', 6), ''), (between('a b', 6), ''))
    body = ''.join(para(run(content, EAST_ASIAN + properties)) for content, properties in rows)
    for name, kind, extra in (('lines', 'lines', ''), ('lc0', 'linesAndChars', ' w:charSpace="0"'),
                              ('lc2048', 'linesAndChars', ' w:charSpace="2048"'),
                              ('lc12288', 'linesAndChars', ' w:charSpace="12288"'),
                              ('lcm2048', 'linesAndChars', ' w:charSpace="-2048"')):
        final = grid(kind, 360, extra)
        yield f'{name}-base', package(body, final)
        yield f'{name}-ja', japanese(package(body, final))
        yield f'{name}-bal', package(body, final, settings=settings(balanced))
        yield f'{name}-all', japanese(package(body, final, settings=settings(every, control)))


def number_words(language, numbers, values):
    """One list for each value, so that every item shows the start of its list."""
    levels = ''.join(
        f'<w:abstractNum w:abstractNumId="{index}"><w:multiLevelType w:val="multilevel"/>'
        + lvl(0, numbers, '%1', start=value, indent=ind(left=7200, hanging=7200)) + '</w:abstractNum>'
        for index, value in enumerate(values))
    lists = ''.join(f'<w:num w:numId="{index + 1}"><w:abstractNumId w:val="{index}"/></w:num>' for index in range(len(values)))
    parts = package(''.join(para(str(value), num_pr(0, index + 1)) for index, value in enumerate(values)),
                    numbering=levels + lists)
    return restyled(parts, LANGUAGE, f'<w:lang w:val="{language}" w:eastAsia="en-US" w:bidi="ar-SA"/>')


def restyled(parts, old, new):
    """The same document with one piece of its styles replaced."""
    assert old in parts['word/styles.xml'], old
    return {**parts, 'word/styles.xml': parts['word/styles.xml'].replace(old, new)}


def number_word_cases():
    special = (130, 140, 150, 160, 170, 171, 172, 180, 181, 182, 190, 191, 199, 200, 201, 202, 280, 281, 300, 301,
               400, 500, 600, 700, 800, 880, 900, 999, 1000, 1001, 1002, 1021, 1071, 1080, 1081, 1100, 1101, 1200, 1900, 1999,
               2000, 2001, 2080, 2100, 3000, 7000, 8000, 10000, 11000, 12345, 20000, 21000, 21001, 30000, 31000, 32000, 32767)
    big = (32768, 40000, 65535, 80000, 100000, 200000, 999999, 1000000, 1000001, 2000000)
    variants = (1, 2, 3, 8, 11, 16, 17, 21, 30, 31, 61, 70, 71, 72, 77, 80, 81, 90, 91, 99, 100, 101, 200, 1000, 2000)
    for numbers in ('cardinalText', 'ordinalText'):
        for language in ('de-DE', 'fr-FR'):
            for start in range(1, 126, 25):
                yield f'{numbers}-{language}-{start:03d}', number_words(language, numbers, range(start, start + 25))
            for start in range(0, len(special), 20):
                yield f'{numbers}-{language}-s{start:02d}', number_words(language, numbers, special[start:start + 20])
            yield f'{numbers}-{language}-big', number_words(language, numbers, big)
        for language in ('de-AT', 'de-CH', 'fr-CA', 'fr-BE', 'fr-CH', 'fr-LU'):
            yield f'{numbers}-{language}-var', number_words(language, numbers, variants)
        for language in ('es-ES', 'it-IT', 'nl-NL', 'pt-BR', 'sv-SE', 'ru-RU', 'pl-PL', 'zh-CN', 'ko-KR'):
            yield f'{numbers}-{language}-oth', number_words(language, numbers, (1, 2, 3, 11, 21, 100, 101, 1000))


def large_number_word_cases():
    values = (100100, 101000, 101001, 110000, 111111, 121000, 201000, 301001, 180000, 280000, 380080, 80080, 200200, 300000,
              100001, 100101, 201101, 999999, 1000000)
    for numbers in ('cardinalText', 'ordinalText'):
        for language in ('de-DE', 'fr-FR', 'en-US'):
            yield f'{numbers}-{language}', number_words(language, numbers, values)


def language_document(value=None, east_asia=None, *, language=None, font='', size=24, properties='', normal='',
                      content='Item 0 Imte MMM iii 123'):
    """Four equal paragraphs. The languages are those of the document defaults,
    unless `language` gives the whole element."""
    if language is None:
        language = ('<w:lang' + (f' w:val="{value}"' if value else '') + (f' w:eastAsia="{east_asia}"' if east_asia else '')
                    + ' w:bidi="ar-SA"/>')
    parts = restyled(package(para(run(content, properties)) * 4), LANGUAGE, language)
    if font:
        parts = restyled(parts, 'w:ascii="Times New Roman" w:hAnsi="Times New Roman"', f'w:ascii="{font}" w:hAnsi="{font}"')
    parts = restyled(parts, '<w:sz w:val="24"/><w:szCs w:val="24"/>', f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>')
    return restyled(parts, NORMAL, f'{NORMAL}<w:rPr>{normal}</w:rPr>') if normal else parts


def default_language_cases():
    document = language_document
    japanese_text, english_text = '<w:lang w:val="ja-JP"/>', '<w:lang w:val="en-US"/>'
    yield 'val-ja-ea-ja', document('ja-JP', 'ja-JP')
    yield 'val-ja-ea-en', document('ja-JP', 'en-US')
    yield 'val-en-ea-ja', document('en-US', 'ja-JP')
    yield 'val-ja-only', document('ja-JP')
    yield 'none', document(language='')
    yield 'val-zh', document('zh-CN', 'en-US')
    yield 'val-ko', document('ko-KR', 'en-US')
    yield 'val-ja-arial', document('ja-JP', 'en-US', font='Arial')
    yield 'val-ja-courier', document('ja-JP', 'en-US', font='Courier New')
    yield 'val-ja-sz20', document('ja-JP', 'en-US', size=20)
    yield 'val-ja-sz48', document('ja-JP', 'en-US', size=48)
    yield 'run-ja', document(language=LANGUAGE, properties=japanese_text)
    yield 'normal-ja', document(language=LANGUAGE, normal=japanese_text)
    yield 'val-ja-run-en', document('ja-JP', 'en-US', properties=english_text)
    yield 'val-ja-run-font', document('ja-JP', 'en-US', properties='<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/>')
    yield 'val-ja-normal-en', document('ja-JP', 'en-US', normal=english_text)
    yield 'val-ja-kana', document('ja-JP', 'en-US', content='Item \u3042\u3044\u3046 abc')
    yield 'val-ja-digits', document('ja-JP', 'en-US', content='0123456789')


def default_east_asian_font_cases():
    def document(font, value='ja-JP', **options):
        return restyled(language_document(value, 'en-US', **options), ' w:eastAsia="Times New Roman"',
                        f' w:eastAsia="{font}"' if font else '')

    for name, font in (('gothic', 'MS Gothic'), ('mincho', 'MS Mincho'), ('meiryo', 'Meiryo'), ('absent', None),
                       ('arial', 'Arial'), ('yugothic', 'Yu Gothic')):
        yield f'ea-{name}', document(font)
        yield f'ea-{name}-kana', document(font, content='Item \u3042\u3044\u3046 abc')
    yield 'en-ea-gothic', document('MS Gothic', 'en-US')
    yield 'ea-gothic-run-ea', document('MS Gothic', properties='<w:rFonts w:eastAsia="Meiryo"/>')
    yield 'ea-gothic-run-hint', document('MS Gothic', properties='<w:rFonts w:hint="default"/>')
    yield 'ea-gothic-run-lang-all', document('MS Gothic', properties='<w:lang w:val="en-US" w:eastAsia="en-US"/>')


def broken_words(separator, count):
    return ' '.join(f'extra{separator}ordinary{index} syl{separator}la{separator}ble' for index in range(count))


def justified_break_cases():
    """Break characters inside the words of justified and left-aligned lines."""
    for name, separator in (('hyphen', '-'), ('endash', '\u2013'), ('softtext', '\u00ad'), ('slash', '/'), ('emdash', '\u2014')):
        body = (para(f'{name} justified: ' + broken_words(separator, 24), BOTH)
                + para(f'{name} left: ' + broken_words(separator, 24)))
        for font, properties in (('Arial', ARIAL), ('Courier New', COURIER)):
            body += para(run(f'{name} {font}: ' + broken_words(separator, 16), properties + '<w:sz w:val="22"/>'), BOTH)
        yield name, package(body)


def note_mark_font_cases():
    """Note marks in three fonts, with every letter or symbol of a format."""
    for name, font in (('times', ''), ('arial', '<w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:cs="Arial"/>'),
                       ('courier', '<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Courier New"/>')):
        for numbers, count in (('lowerLetter', 26), ('upperLetter', 26), ('chicago', 8)):
            if (name, numbers) == ('times', 'chicago'):
                continue  # note_mark_cases has these
            for size in (24, 28):
                sized = f'<w:sz w:val="{size}"/>'
                mark = f'<w:r><w:rPr>{font}{sized}{SUPERSCRIPT}</w:rPr>'
                body = ''.join(para(run('Para', sized) + f'{mark}<w:footnoteReference w:id="{index}"/></w:r>' + run(' tail', sized))
                               for index in range(2, count + 2))
                notes = ''.join(f'<w:footnote w:id="{index}">' + para(f'{mark}<w:footnoteRef/></w:r>' + run(' Note', sized))
                                + '</w:footnote>' for index in range(2, count + 2))
                yield f'{name}-{numbers}-{size}', package(
                    body, section(notes=f'<w:footnotePr><w:numFmt w:val="{numbers}"/></w:footnotePr>'), notes={'footnotes': notes})


def hyphen_element_cases():
    """Non-breaking and soft hyphens, as elements and as characters."""
    def piece(content):
        return f'<w:t xml:space="preserve">{content}</w:t>'

    for name, font in (('arial', ARIAL), ('courier', COURIER),
                       ('times', '<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/>')):
        properties = font + '<w:sz w:val="22"/>'

        def elements(tag):
            return f'<w:r><w:rPr>{properties}</w:rPr>' + ''.join(
                f'<w:{tag}/>'.join(map(piece, ('extra', f'ordinary{index} syl', 'la', 'ble '))) for index in range(16)) + '</w:r>'

        def characters(separator):
            return run(broken_words(separator, 16), properties)

        yield name, package(''.join(para(run(label + ': ', properties) + content, align) for label, content, align in (
            ('nbh element', elements('noBreakHyphen'), ''), ('nbh text', characters('\u2011'), ''),
            ('soft element', elements('softHyphen'), ''), ('soft text', characters('\u00ad'), ''),
            ('nbh element j', elements('noBreakHyphen'), BOTH), ('soft text j', characters('\u00ad'), BOTH))))


# --- round 4: leaders, decimal stops in cells, spaces in justified lines, long words, hyphens

LEADERS = ('dot', 'hyphen', 'underscore', 'middleDot')
NBSP = '\u00a0'
HALVES = (4680, 4680)
SPREAD = '<w:jc w:val="distribute"/>'
CELL_108 = '<w:tblCellMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar>'


def settings_for(mode=15, stop=720, extra=''):
    """Settings with a compatibility element before the one `package` adds."""
    return (f'<w:defaultTabStop w:val="{stop}"/><w:compat>{extra}<w:compatSetting w:name="compatibilityMode" '
            f'w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>')


def cell_table(rows, widths=HALVES, **options):
    """A table from rows of cell contents."""
    return tbl(''.join(tr(''.join(tc(content, width) for content, width in zip(row, widths))) for row in rows), widths, **options)


def tabbed(content):
    """Runs in which `|` stands for a tab and `/` for a line break."""
    return ''.join({'|': TAB, '/': LINE_BREAK}.get(piece) or run(piece) for piece in re.findall(r'[^|/]+|[|/]', content))


def decimal_leader_table():
    def cell(content, leader):
        return para(content, tabs(('decimal', 1440, leader)))

    return around(cell_table([(cell(value, leader), cell(TAB + run(value), leader))
                              for value, leader in zip(('1.5', '123.45', 'abc', '7'), LEADERS)]))


def tab_leader_cases():
    """Leader characters: their pitch and origin in many fonts and places."""
    def entry(index, position, font='', leader=None, **properties):
        tab = f'<w:r><w:rPr>{font}</w:rPr><w:tab/></w:r>' if font else TAB
        return para(run(text(f'Entry {index}', index % 4, index)) + tab + run(str(index * 37 + 5)),
                    ppr(tabs=tabs(('right', position, leader or LEADERS[index % 4])), **properties))

    def entries(count, position, **properties):
        return ''.join(entry(index, position, **properties) for index in range(count))

    def fonts(*values):
        pairs = [(font, leader) for font in values for leader in LEADERS]
        return package(''.join(entry(index, 9360, font, leader) for index, (font, leader) in enumerate(pairs)))

    def sizes(font, *values):
        return fonts(*(f'{font}<w:sz w:val="{size}"/>' for size in values))

    yield 'spaced-tab', fonts(*(f'<w:spacing w:val="{value}"/>' for value in (20, -10, 7)))
    yield 'scaled-tab', fonts(*(f'<w:w w:val="{value}"/>' for value in (150, 80)))
    yield 'sizes-times', sizes('', 14, 18, 20, 22, 26, 29, 44)
    yield 'sizes-arial', sizes(ARIAL, 14, 18, 20, 22, 26, 29)
    yield 'sizes-courier', sizes(COURIER, 14, 18, 20, 22, 26, 29)
    yield 'bold-italic', fonts('<w:b/>', '<w:i/>', '<w:b/><w:i/>', ARIAL + '<w:b/>', COURIER + '<w:i/>')
    yield 'vertical-align', fonts(SUPERSCRIPT, '<w:position w:val="6"/>', '<w:caps/>', '<w:smallCaps/>')
    yield 'indents', package(''.join(
        entry(index, 9000, ind=ind(left=360 * index + 10, hanging=100 * index)) for index in range(8)))
    yield 'aligned-paragraphs', package(''.join(
        para(run(f'Aligned {align} {index}') + TAB + run('12'), tabs(('left', 4000 + 111 * index, LEADERS[index])) + jc(align))
        for align in ('center', 'right', 'both') for index in range(4)))
    yield 'justified-wrap', package(''.join(
        para(run(f'Lead {index}') + TAB + run(words(30, index)), tabs(('left', 4000 + 111 * index, LEADERS[index])) + BOTH)
        for index in range(4)))
    yield 'columns', package(entries(60, 4000), section('<w:cols w:num="2" w:space="723"/>'))
    yield 'furniture', package(
        para('Body'), section(references=reference('header', 'header1') + reference('footer', 'footer1')),
        stories={'header1': ('header', entries(4, 9000)), 'footer1': ('footer', entries(4, 9100))})
    yield 'cells', package(around(cell_table(
        [(entries(5, 2500), entries(5, 2600, jc=CENTER), entries(5, 2611, jc=BOTH))], (3001, 3177, 3000))))
    inner = cell_table([(entries(5, 1500), entries(5, 1600))], (2000, 2111))
    yield 'cells-nested-margins', package(around(cell_table(
        [(inner + para('after'), entries(5, 3500, jc=RIGHT))], cell_margins=CELL_108)))
    indented = ''.join(entry(index, 4000, ind=ind(left=100 * index, firstLine=77)) for index in range(5))
    wrapped = ''.join(para(run(f'w{index}') + TAB + run(words(20, index)), tabs(('left', 1500, LEADERS[index])))
                      for index in range(4))
    yield 'cells-indented', package(around(cell_table([(indented, wrapped)])))
    styled = ''.join(entry(index, 4000, font) for index, font in enumerate((
        '<w:b/>', '<w:color w:val="FF0000"/>', ARIAL + '<w:sz w:val="32"/>', COURIER, '<w:u w:val="single"/>', '<w:strike/>',
        '<w:position w:val="8"/>', SUPERSCRIPT)))
    yield 'cells-styled', package(around(cell_table([(styled, 'side')])))
    yield 'narrow-gaps', package(''.join(
        para(run('x' * 10) + TAB + run('end'), tabs(('left', 1200 + 13 * index, LEADERS[index % 4]))) for index in range(40)))
    yield 'cell-decimal-leader', package(decimal_leader_table())
    yield 'ptab', package(''.join(
        para(run(f'P{index}') + f'<w:r><w:ptab w:relativeTo="margin" w:alignment="right" w:leader="{leader}"/></w:r>' + run('99'))
        for index, leader in enumerate(LEADERS)))


def cell_decimal_cases():
    """The decimal stop that aligns the text of a table cell without a tab."""
    values = ('1.5', '123.456', 'abc', '1,000.25 kg', '-3.5', '12 34.5')
    stop = ('decimal', 1440)
    one = tabs(stop)

    def table(make, **options):
        return package(around(cell_table([[make(value, column) for column in range(2)] for value in values])), **options)

    for label, stops in (('decimal-left', (stop, ('left', 2160))), ('decimal-decimal', (stop, ('decimal', 2880))),
                         ('decimal-right', (stop, ('right', 3000))), ('right-decimal', (('right', 700), stop)),
                         ('bar-decimal', (('bar', 400), stop))):
        yield f'stops-{label}', table(lambda value, column: para(tabbed(value + '|7.25' * column), tabs(*stops)))
    yield 'tabs-after', table(lambda value, column: para(tabbed(value + '|x' + '|9.5' * column), one))
    yield 'two-leading-tabs', table(
        lambda value, column: para(tabbed('|' * (1 + column) + value + '|end'), tabs(stop, ('left', 2600))))
    for align in ('both', 'distribute', 'end', 'start'):
        yield f'jc-{align}', table(lambda value, column: para(value + f' {words(14, 2)}' * column, one + jc(align)))
    yield 'wrapped', table(lambda value, column: para(f'{words(3 + column * 5, 1)} {value} {words(12, 3)}', one))
    yield 'short-lines', table(lambda value, column: para(tabbed(value + '/2.75/word' + '/99' * column), one))
    yield 'breaks-centered', table(lambda value, column: para(tabbed(value + '/2.75/word'), one + CENTER))
    yield 'indent-beyond', table(lambda value, column: para(value, tabs(('decimal', 400 + column * 300)) + ind(left=720)))
    yield 'indent-hanging', table(
        lambda value, column: para(value, one + (ind(left=720, hanging=360) if column else ind(firstLine=500))))
    yield 'indent-right-center', table(
        lambda value, column: para(value, one + (ind(left=720, right=300) if column else ind(firstLine=500)) + CENTER))
    yield 'beyond-cell', table(lambda value, column: para(value, tabs(('decimal', 4600 + 300 * column))))
    yield 'leading-space', table(lambda value, column: para(' ' * (1 + column) + value + '  ', one))
    yield 'mixed-runs', table(
        lambda value, column: para(run(value[:2], ARIAL if column else '<w:b/>') + run(value[2:]), one))
    yield 'cell-margins', package(around(cell_table(
        [(para(value, one), para(value, one + CENTER)) for value in values], cell_margins=CELL_108)))
    yield 'empty-and-spaces', package(around(cell_table([(para('', one), para(run('a') + TAB, one))])))
    levels = ('<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/>'
              '<w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="360" w:hanging="360"/></w:pPr></w:lvl>'
              '</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>')
    yield 'numbered', table(
        lambda value, column: para(value, num_pr(0) + tabs(('decimal', 1440 + 720 * column))), numbering=levels)
    yield 'body', package(''.join(para(value, one) for value in values))


def cell_decimal_tab_cases():
    """Cells with a decimal stop whose text has tabs, and forms of numbers."""
    texts = ('1.5|x', '|1.5|x', '||1.5', 'a|bb|ccc', '1.5||x', '1.5|22.75|3.125', 'ab|', '12345678901234.5|x')
    one = tabs(('decimal', 1440))

    def table(properties, tail=lambda column: '', **options):
        return package(around(cell_table(
            [[para(tabbed(content) + tail(column), properties(column)) for column in range(2)] for content in texts])), **options)

    def stepped(column):
        return tabs(('decimal', 1440 + 1440 * column))

    yield 'tabs-1440-2880', table(stepped)
    yield 'tabs-default-360', table(lambda column: tabs(('decimal', 1000 + 1000 * column)), settings=settings_for(stop=360))
    yield 'tabs-indented', table(lambda column: stepped(column) + ind(left=500, firstLine=100 * column))
    yield 'tabs-centered', table(lambda column: one + (CENTER if column else RIGHT))
    yield 'tabs-wrapped', table(lambda column: one + (BOTH if column else jc('left')),
                                lambda column: run(' ' + words(14, column)))
    forms = ('abc. de', 'x5y.2', '$12.50', '(3.5)', '1.234.567', '50%', 'No 7a', '.75', '1,234', 'a,b.c', '12-34', '1 ')
    yield 'number-forms', package(around(cell_table([(para(form, one), para(form[::-1], one)) for form in forms])))
    yield 'jc-distribute', table(lambda column: one + (SPREAD if column else BOTH))
    yield 'compat-12', table(stepped, settings=settings_for(12))


def decimal_table(rows, positions=(1440, 1440, 1440)):
    """A document with a table whose columns each have one decimal stop."""
    count = len(rows[0])
    return package(around(cell_table(
        [[para(tabbed(content), tabs(('decimal', position))) for content, position in zip(row, positions)] for row in rows],
        (9360 // count,) * count)))


def cell_decimal_count_cases():
    """One to three tabs, and line breaks, against two decimal stops."""
    for name, texts in (
            ('one-tab', ('|a', '|1.5', 'a|b', '1.5|', '|', ' |a', '1|', '|' + words(16, 2), '|a b c', '|.5', 'abc def|g')),
            ('two-tabs', ('|a|', '|a|b', '||a', 'a||b', 'a|b|', '|1.5|22.5', '||', '|1.5 |x')),
            ('three-tabs', ('|a|b|c', '|||a', 'a|||b', 'a|b|c|d')),
            ('breaks', ('|a/|b', 'a/|b', '|a/b', 'a|b/|c', '|a/b|c', '|a|b/|c', '||a/|b/c'))):
        yield name, decimal_table([(content, content) for content in texts], (1440, 1000))


def cell_decimal_neighbour_cases():
    """Decimal stops in rows where some cells start with a tab."""
    yield 'none-tab', decimal_table((('1.5', '|1.5'),) * 3)
    yield 'tab-none', decimal_table((('|1.5', '1.5'),) * 3)
    yield 'tab-tab', decimal_table((('|1.5', '|1.5'),) * 3)
    yield 'tab-only', decimal_table((('|1.5',),) * 3)
    yield 'tab-tab-1000', decimal_table((('|1.5', '|1.5'),) * 3, (1440, 1000))
    yield 'none-tab-letters', decimal_table((('a', '|a'), ('abc', '|abc'), ('1.5', '|.5')))
    yield 'none-tab-x', decimal_table((('1.5', '|1.5|x'), ('1.5', '1.5|x'), ('1.5', '||x')))
    yield 'plain-first-tab-tab', decimal_table((('x', '|1.5', '|1.5'), ('x', '|1.5', '1.5|x')))
    yield 'one-row', decimal_table((('|1.5', '|1.5'),))


def cell_decimal_variant_cases():
    """Documents of other cohorts with one property changed. The program that
    changed them packed the parts in name order with the time of its run."""
    with_tab = dict(text_boundary_cases())['cell-decimal-with-tab']
    for name, parts, pattern, replacement in (
            ('w-noborder', with_tab, '<w:tblBorders>.*?</w:tblBorders>', ''),
            ('w-onerow', with_tab, '(<w:tr>.*?</w:tr>).*</w:tr>', r'\1'),
            ('w-row2', with_tab, '(<w:tr>.*?</w:tr>){2}.*</w:tr>', r'\1'),
            ('l-noleader', package(decimal_leader_table()), r' w:leader="\w+"', ''),
            ('n-leader', decimal_table((('1.5', '|1.5'),) * 3), 'w:val="decimal"', 'w:val="decimal" w:leader="dot"')):
        parts = dict(sorted(parts.items()))
        parts['word/document.xml'] = re.sub(pattern, replacement, parts['word/document.xml'])
        yield name, Captured(parts, [(2026, 12, 20, 20, 28, 12)] * len(parts))


def justified_space_cases():
    """Leading and fixed-width spaces in justified and distributed lines."""
    def joined(count, separator):
        return separator.join(words(1, index) for index in range(count))

    for label, lead in (('space', ' '), ('three-spaces', '   '), ('nbsp', NBSP), ('two-nbsp', NBSP * 2), ('emspace', '\u2003'),
                        ('tab-space', '| ')):
        def line(count, seed):
            return tabbed(lead + text('Line', count, seed))

        first = run(text('First', 5)) + LINE_BREAK
        yield f'lead-{label}', package(
            para(line(26, 1), BOTH) + para(first + line(26, 3), BOTH)
            + para(first + line(6, 3) + LINE_BREAK + run(text('Last', 20)), BOTH)
            + para(run(text('Distribute', 5)) + LINE_BREAK + line(26, 3), SPREAD))
    for label, space in (('emspace', '\u2003'), ('enspace', '\u2002'), ('thin', '\u2009'), ('figure', '\u2007'),
                         ('narrow', '\u202f'), ('ideographic', '\u3000'), ('nbsp', NBSP)):
        mixed = ' '.join(f'{words(1, index)}{" " if index % 3 else space}{words(1, index + 3)}' for index in range(30))
        yield f'inner-{label}', package(
            para(mixed, BOTH) + para(mixed, SPREAD) + para(f'{mixed} {mixed}', ind(left=900, right=777) + BOTH))
        if label in ('emspace', 'enspace', 'nbsp'):
            yield f'only-{label}', package(para(joined(60, space), BOTH) + para(f'Lead {joined(40, space)} tail', BOTH))
    yield 'nbsp-space-pairs', package(''.join(
        para(joined(40, separator), BOTH) for separator in (NBSP + ' ', ' ' + NBSP, f' {NBSP} ', '  ')))
    cell = (para(tabbed(f'{text("Break", 4)}/ {text("next", 20, 2)}'), BOTH) + para('  ' + text('Lead', 20, 3), BOTH)
            + para(' '.join(words(1, index) + NBSP + words(1, index + 2) for index in range(16)), BOTH)
            + para(tabbed(f'Tab|{text("next", 20, 2)}'), BOTH)
            + para(tabbed(f'A b|{text("next", 3, 2)}/{text("more", 20)}'), BOTH)
            + para(f'{text("Ends", 3)}-{text("More", 20)}', BOTH))
    widths = (6000, 3360)
    yield 'cells', package(around(cell_table([(cell, cell.replace(BOTH, SPREAD))], widths)))
    yield 'cells-no-expand', package(around(cell_table([(cell, 'x')], widths)),
                                     settings=settings_for(extra='<w:doNotExpandShiftReturn/>'))


def long_word_cases():
    """Words longer than the line."""
    letters = 'X' * 120

    def document(word, properties=BOTH):
        return (para(f'Lead words then {word} tail words', properties) + para(text('Plain', 20), properties)
                + para(word, properties) + para(f'A {word} {word[:70]} b c d {text("more", 20)}', properties))

    yield 'letters', package(document(letters))
    yield 'digits', package(document('1234567890' * 14))
    yield 'url', package(document('https://example.com/' + 'abc.def/123-' * 12))
    yield 'url-plain', package(document('https://example.com/' + 'abc.def/123?x=' * 10))
    yield 'distribute', package(document(letters, SPREAD))
    yield 'left', package(document(letters, ''))
    mixed = ''.join(run('X' * 15, properties) for properties in ('', '<w:b/>', ARIAL, '<w:i/>') * 2)
    yield 'mixed-runs', package(para(run('Lead words then ') + mixed + run(' tail words'), BOTH) + para(mixed, BOTH)
                                + para(run('A ') + mixed + run(' ') + mixed + run(' b c'), BOTH))
    yield 'cells', package(around(cell_table([(document('X' * 60), document('Yy' * 25, SPREAD))])))
    yield 'indents', package(document(letters, ind(left=720, right=500, firstLine=360) + BOTH))
    yield 'breaks', package(para(tabbed(f'Lead words then {letters} tail words/again {letters} tail/end'), BOTH))


def hyphen_font_cases():
    """Non-breaking and soft hyphens between words in four fonts."""
    for label, font in (('times', ''), ('arial', ARIAL), ('courier', COURIER), ('times-bold', '<w:b/>')):
        hyphen = f'<w:r>{f"<w:rPr>{font}</w:rPr>" if font else ""}<w:noBreakHyphen/></w:r>'
        elements = run('Element ', font) + ''.join(
            run(words(1, index), font) + hyphen + run(words(1, index + 5) + ' ', font) for index in range(26))
        yield f'element-{label}', package(para(elements) + para(elements, BOTH))
        for name, character in (('u2011', '\u2011'), ('u00ad', '\u00ad')):
            literal = run('Literal ' + ' '.join(words(1, index) + character + words(1, index + 5) for index in range(26)), font)
            yield f'{name}-{label}', package(para(literal) + para(literal, BOTH))


# --- round 4: list start overrides, adjacent tables, percent widths, cell spacing, label sizes, border styles

CELL_MARGINS = margin(0, 108, 0, 108, 'tblCellMar')
THIRDS = (3120, 3120, 3120)


def table_width(value, kind='pct'):
    return f'<w:tblW w:w="{value}" w:type="{kind}"/>'


def table_borders(*arguments):
    return f'<w:tblBorders>{edges(*arguments)}</w:tblBorders>'


def list_starts(number, *starts):
    """A list on the shared levels with (level, start) overrides."""
    return f'<w:num w:numId="{number}"><w:abstractNumId w:val="0"/>' + ''.join(
        f'<w:lvlOverride w:ilvl="{level}"><w:startOverride w:val="{start}"/></w:lvlOverride>' for level, start in starts) + '</w:num>'


def list_sequence(second_label, order, *overridden):
    """Items of (list, level); list 1 has no overrides."""
    body = para(text('Before the lists', 6)) + ''.join(
        para(text(f'Item {index} of list {number}', 4, index), num_pr(level, number)) for index, (number, level) in enumerate(order))
    levels = lvl(0, 'decimal', '%1.') + lvl(1, 'lowerLetter', second_label)
    return package(body, numbering=numbering(levels, list_starts(1) + ''.join(overridden)))


def contextual_paragraph(label):
    return para(label, spacing(before=240, after=240) + CONTEXTUAL)


def list_start_and_border_cases():
    """List start overrides, tables that touch and borders that fill a page."""
    yield 'list-start-up', list_sequence('%2)', ((1, 0), (2, 0), (3, 0), (2, 0), (1, 0), (3, 0), (2, 0)),
                                         list_starts(2, (0, 4)), list_starts(3, (0, 8)))
    yield 'list-start-down', list_sequence('%2)', ((2, 0), (2, 0), (3, 0), (2, 0), (3, 0), (1, 0), (2, 0)),
                                           list_starts(2, (0, 5)), list_starts(3, (0, 2)))
    yield 'list-start-level1', list_sequence(
        '%2)', ((1, 0), (1, 1), (1, 1), (2, 1), (2, 1), (1, 1), (2, 1), (1, 0), (2, 1), (1, 1), (2, 1)), list_starts(2, (1, 5)))
    yield 'list-start-seeded', list_sequence('%2)', ((1, 0), (2, 1), (2, 0), (1, 0), (2, 0)), list_starts(2, (0, 9)))
    yield 'ctx-body-table', package(
        para('Plain first') + contextual_paragraph('Contextual before the table')
        + cell_table((('Cell A', 'Cell B'), ('Cell C', 'Cell D')))
        + contextual_paragraph('Contextual after the table') + contextual_paragraph('Contextual second') + para('Plain last'))
    for sizes in ((24, 4), (4, 24), (24, 24), (48, 8)):
        yield 'adj-{}-{}'.format(*sizes), package(
            para('Before the tables') + ''.join(tbl(rows3(), THIRDS, borders=table_borders(size)) for size in sizes)
            + para('After the tables'))

    def ruled(borders):
        return ''.join(para(f'Ruled {index:03d}', borders) + para(f'Plain {index:03d}') for index in range(1, 51))

    yield 'border-page-fill-box', package(ruled(box(12, 4)))
    for bottom in (1420, 1430):
        yield f'border-page-fill-top-margin-{bottom}', package(
            ruled(box(12, 4, ('top',))), section(margins=margins(bottom=bottom)))


def list_restart_cases():
    """Start overrides when the second level restarts or names the first."""
    yield 'list-start-own-restart', list_sequence(
        '%1%2)', ((2, 0), (2, 1), (2, 1), (2, 0), (2, 1), (1, 0), (1, 1), (2, 1), (2, 0), (2, 1)), list_starts(2, (1, 5)))
    yield 'list-start-seeded-label', list_sequence(
        '%1%2)', ((1, 0), (2, 1), (2, 1), (2, 0), (2, 1), (1, 0), (2, 0), (2, 1)), list_starts(2, (0, 9)))
    yield 'list-start-both-levels', list_sequence(
        '%1%2)', ((1, 0), (1, 1), (2, 0), (2, 1), (2, 1), (1, 1), (2, 0), (2, 1), (1, 0), (1, 1), (2, 1)),
        list_starts(2, (0, 4), (1, 3)))


def table_and_label_cases():
    """Contextual spacing in cells, tables that touch, percent widths, cell
    spacing and the height of list labels."""
    context = contextual_paragraph
    rows = (tr(tc('Merged owner', 3120, '<w:vMerge w:val="restart"/>') + tc(context('Normal r0c1'), 3120)
               + tc(context('Normal r0c2'), 3120))
            + tr(tc(para('<w:r/>', style('StyleA')), 3120, '<w:vMerge/>') + tc(context('Normal r1c1'), 3120)
                 + tc(context('Normal r1c2'), 3120))
            + tr(tc('Plain r2c0', 3120) + tc(context('Normal r2c1'), 3120) + tc('Plain r2c2', 3120)))
    yield 'ctx-vmerge', package(around(tbl(rows, THIRDS)), styles=STYLES)
    inner = cell_table([(context('Inner A'), context('Inner B'))], (2000, 2000))
    yield 'ctx-nested', package(around(cell_table(
        [(context('Outer above') + inner + context('Outer below'), context('Outer right'))])))

    def bordered(size, exact=None, **options):
        return tbl(rows3(row=lambda index: height(700, 'exact') if index == exact else ''), THIRDS,
                   borders=table_borders(size), **options)

    def spaced(value):
        return f'<w:tblCellSpacing w:w="{value}" w:type="dxa"/>'

    uneven, narrow = (1500, 3000, 2000), (2000, 2000, 2000)
    for mode in (12, 15):
        for name, tables in (
                ('exact-last', bordered(24, 2) + bordered(24)), ('exact-first', bordered(24) + bordered(24, 0)),
                ('exact-both', bordered(24, 2) + bordered(24, 0)),
                ('margins', bordered(24, cell_margins=CELL_MARGINS) + bordered(8, cell_margins=CELL_MARGINS) * 2),
                ('spaced', bordered(24) + bordered(24, cell_spacing=spaced(60)))):
            yield f'adj-{name}-m{mode}', package(para('Before') + tables + para('After'), settings=settings_for(mode))

        def single(widths=THIRDS, **options):
            return package(around(tbl(rows3(widths), widths, **options)), settings=settings_for(mode))

        for value in (1500, 2500, 5000):
            for layout, name in ((FIXED, 'fixed'), ('', 'auto')):
                yield f'pct-{value}-{name}-m{mode}', single(width=table_width(value), layout=layout, cell_margins=CELL_MARGINS)
        yield f'pct-5000-fixed-uneven-m{mode}', single(uneven, width=table_width(5000), cell_margins=CELL_MARGINS)
        yield f'pct-4000-fixed-ind-m{mode}', single(width=table_width(4000), cell_margins=CELL_MARGINS,
                                                    indent='<w:tblInd w:w="720" w:type="dxa"/>')
        yield f'pct-4000-fixed-center-m{mode}', single(width=table_width(4000), cell_margins=CELL_MARGINS, align=CENTER)
        yield f'pct-5000-fixed-nomargin-m{mode}', single(width=table_width(5000))
        yield f'space-60-m{mode}', single(cell_spacing=spaced(60), cell_margins=CELL_MARGINS)
        yield f'space-20-m{mode}', single(cell_spacing=spaced(20))
        yield f'space-120-uneven-m{mode}', single(uneven, cell_spacing=spaced(120))
        yield f'space-60-dxa-m{mode}', single(narrow, width=table_width(6000, 'dxa'), cell_spacing=spaced(60))
        yield f'space-60-auto-m{mode}', single(narrow, layout='', cell_spacing=spaced(60))
        yield f'space-60-nomargin-m{mode}', single(cell_spacing=spaced(60))
    for font, name in (('', 'tnr'), (ARIAL, 'arial')):
        for size in (28, 48):
            yield f'label-{name}-{size}', listed(outline(properties=f'{font}<w:sz w:val="{size}"/>'))
    big = outline(properties=ARIAL + '<w:sz w:val="36"/>')
    yield 'label-exact', listed(big, spacing=spacing(line=280, lineRule='exact'))
    yield 'label-atleast', listed(big, spacing=spacing(line=480, lineRule='atLeast'))
    yield 'label-auto-360', listed(big, spacing=spacing(line=360, lineRule='auto'))
    yield 'label-before-after', listed(big, spacing=spacing(before=120, after=120))
    yield 'label-empty-text', package(para('Before') + para('<w:r/>', num_pr(0)) * 3 + para('After'), numbering=numbering(big))
    yield 'label-in-cell', package(around(cell_table([(items((0, 1, 0), 8), 'N')])), numbering=numbering(big))
    yield 'label-lowered', listed(outline(properties='<w:position w:val="-12"/><w:sz w:val="36"/>'))
    yield 'label-bullet-40', listed(''.join(
        lvl(index, 'bullet', '\u2022', properties=ARIAL + '<w:sz w:val="40"/>') for index in range(3)))


def border_style_cases():
    """Paragraph boxes in 25 border styles at nine widths."""
    groups = (('single', 'double', 'triple', 'dashed', 'dashSmallGap', 'dotDotDash', 'dashDotStroked', 'thinThickSmallGap',
               'thickThinSmallGap', 'thinThickThinSmallGap'),
              ('thinThickMediumGap', 'thickThinMediumGap', 'thinThickThinMediumGap', 'thinThickLargeGap', 'thickThinLargeGap',
               'thinThickThinLargeGap'),
              ('wave', 'doubleWave', 'dotted', 'dotDash', 'threeDEmboss', 'threeDEngrave', 'outset', 'inset', 'thick'))
    for size in (2, 4, 6, 8, 12, 18, 24, 36, 48):
        for part, kinds in enumerate(groups):
            yield f'border-{size:02d}-{part}', package(para('Lead paragraph') + ''.join(
                para(f'{kind} {size}', box(size, 1, kind=kind)) + para(f'Plain after {kind}') for kind in kinds))


def percent_width_cases():
    """Percent table widths against borders, margins, modes and table styles."""
    table_grid = (
        '<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:tblPr>'
        f'<w:tblInd w:w="0" w:type="dxa"/>{CELL_MARGINS}</w:tblPr></w:style>'
        '<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/>'
        f'<w:tblPr>{table_borders(4)}</w:tblPr></w:style>')
    stepped = (1500, 3000, 1500)
    for mode in (12, 14, 15):
        def table(percent=5000, *, cells=THIRDS, columns=THIRDS, kind='dxa', styles='', **options):
            content = tbl(rows3(cells, kind=kind, content=lambda row, column: f'R{row}C{column} x'), columns,
                          width=table_width(percent), **options)
            if styles:
                content = content.replace('<w:tblPr>', '<w:tblPr><w:tblStyle w:val="TableGrid"/>')
            return package(around(content), styles=styles, settings=settings_for(mode))

        def styled(percent=5000, **options):
            return table(percent, styles=table_grid, borders='', **options)

        for size in (0, 24, 48):
            for percent in (2500, 5000):
                yield f'b{size}-{percent}-m{mode}', table(
                    percent, borders=table_borders(size) if size else '', cell_margins=CELL_MARGINS)
        for name, sides in (('outer', ('top', 'left', 'bottom', 'right')), ('inner', ('insideH', 'insideV')), ('left', ('left',))):
            yield f'{name}48-5000-m{mode}', table(borders=table_borders(48, sides), cell_margins=CELL_MARGINS)
        yield f'nomargin-b24-5000-m{mode}', table(borders=table_borders(24))
        yield f'nomargin-b0-5000-m{mode}', table(borders='')
        for layout, name in ((FIXED, 'fixed'), ('', 'auto')):
            for percent in (2500, 5000):
                yield f'styled-{name}-{percent}-dxa-m{mode}', styled(percent, layout=layout)
                yield f'styled-{name}-{percent}-pct-m{mode}', styled(percent, cells=(1666, 1667, 1667), kind='pct', layout=layout)
        yield f'styled-fixed-5000-narrowgrid-m{mode}', styled(cells=stepped, columns=stepped)
        yield f'styled-auto-5000-narrowgrid-m{mode}', styled(cells=stepped, columns=stepped, layout='')
        yield f'styled-fixed-5000-stalegrid-m{mode}', styled(cells=stepped)


def stems(label, build):
    """The cases of `build` under the file stems of their capture."""
    return lambda: ((f'{label}{name}', parts) for name, parts in build())


# Each cohort names the folder of its first capture and the generator of
# (original file stem, parts) pairs.
COHORTS = {
    'probe-chars-hidden': ('agent-chars/probe-hidden', hidden_mark_cases),
    'probe-chars-hidden2': ('agent-chars/probe-hidden2', hidden_mark_property_cases),
    'probe-chars-hidden3': ('agent-chars/probe-hidden3', hidden_mark_merge_cases),
    'probe-chars-position': ('agent-chars/probe-position', position_cases),
    'probe-chars-scale': ('agent-chars/probe-scale', scale_cases),
    'probe-chars-smallcaps': ('agent-chars/probe-smallcaps', small_caps_cases),
    'probe-chars-smallcaps2': ('agent-chars/probe-smallcaps2', small_caps_class_cases),
    'probe-chars-trackfit': ('agent-chars/probe-trackfit', tracking_fit_cases),
    'probe-frames-autowidth': ('agent-frames/probe-autowidth', frame_auto_width_cases),
    'probe-frames-autowidth2': ('agent-frames/probe-autowidth2', frame_auto_width_lines_cases),
    'probe-frames-dropcap': ('agent-frames/probe-dropcap', drop_cap_cases),
    'probe-frames-frames': ('agent-frames/probe-frames', frame_wrap_cases),
    'probe-frames-pagesetup': ('agent-frames/probe-pagesetup', fixed_margin_cases),
    'probe-grid-1': ('agent-grid/probe1', grid_cases),
    'probe-grid-2': ('agent-grid/probe2', grid_follow_up_cases),
    'probe-int-lb': ('agent-int/probe-lb', leading_break_cases),
    'probe-int-va': ('agent-int/probe-va', vertical_alignment_cases),
    'probe-notes-adv': ('agent-notes/probe-adv', note_advance_cases),
    'probe-notes-bare': ('agent-notes/probe-bare', bare_cases),
    'probe-notes-bare-on': ('agent-notes/probe-bare-on', bare_widow_control_cases),
    'probe-notes-hf': ('agent-notes/probe-hf', story_spacing_cases),
    'probe-notes-marks': ('agent-notes/probe-marks', note_mark_cases),
    'probe-notes-notes': ('agent-notes/probe-notes', note_cases),
    'probe-notes-refline': ('agent-notes/probe-refline', reference_line_cases),
    'probe-notes-script': ('agent-notes/probe-script', script_cases),
    'probe-notes-split': ('agent-notes/probe-split', note_split_cases),
    'probe-notes-sweep': ('agent-notes/probe-sweep', note_sweep_cases),
    'probe-notes-tail': ('agent-notes/probe-tail', note_tail_cases),
    'probe-num-1': ('agent-num/p1', half_width_grid_cases),
    'probe-pagination-bal': ('agent-pagination/probe-bal', column_balance_cases),
    'probe-pagination-cm': ('agent-pagination/probe-cm', continuous_margin_cases),
    'probe-pagination-nc': ('agent-pagination/probe-nc', next_column_cases),
    'probe-pagination-nc2': ('agent-pagination/probe-nc2', next_column_follow_up_cases),
    'probe-pagination-r3': ('agent-pagination/probe-r3', pagination_follow_up_cases),
    'probe-pagination-sb': ('agent-pagination/probe-sb', space_before_cases),
    'probe-pagination-sb2': ('agent-pagination/probe-sb2', space_before_follow_up_cases),
    'probe-pagination-sm': ('agent-pagination/probe-sm', section_mark_cases),
    'probe-pagination-sm2': ('agent-pagination/probe-sm2', section_mark_follow_up_cases),
    'probe-r2a-h1': ('agent-r2a/h1', hidden_before_table_cases),
    'probe-r2a-s1': ('agent-r2a/s1', scaled_letter_cases),
    'probe-r2b-dec': ('agent-r2b/p-dec', body_tab_cases),
    'probe-r2b-last': ('agent-r2b/p-last', last_line_cases),
    'probe-r2b-ord': ('agent-r2b/p-ord', ordinal_language_cases),
    'probe-r2b-sep': ('agent-r2b/p-sep', separator_cases),
    'probe-r3a-jalang': ('agent-r3a/p-jalang', stems('jl-', default_language_cases)),
    'probe-r3a-jalang2': ('agent-r3a/p-jalang2', stems('jm-', default_east_asian_font_cases)),
    'probe-r3a-lc3': ('agent-r3a/p-lc3', stems('lc3-', mixed_width_grid_cases)),
    'probe-r3a-sc2': ('agent-r3a/p-sc2', stems('sc2-', snapped_grid_cases)),
    'probe-r3a-words': ('agent-r3a/p-words', stems('w-', number_word_cases)),
    'probe-r3a-words2': ('agent-r3a/p-words2', stems('x-', large_number_word_cases)),
    'probe-r3b-justbreak': ('agent-r3b/p-justbreak', stems('probe-justbreak-', justified_break_cases)),
    'probe-r3b-marks': ('agent-r3b/p-marks', stems('marks-', note_mark_font_cases)),
    'probe-r3b-nbh': ('agent-r3b/p-nbh', stems('probe-nbh-', hyphen_element_cases)),
    'probe-r4a-decimal': ('agent-r4a/p-decimal', stems('decimal-', cell_decimal_cases)),
    'probe-r4a-decimal2': ('agent-r4a/p-decimal2', stems('decimal2-', cell_decimal_tab_cases)),
    'probe-r4a-decimal3': ('agent-r4a/p-decimal3', stems('decimal3-', cell_decimal_count_cases)),
    'probe-r4a-decimal4': ('agent-r4a/p-decimal4', stems('decimal4-', cell_decimal_neighbour_cases)),
    'probe-r4a-hyph': ('agent-r4a/p-hyph', stems('hyph-', hyphen_font_cases)),
    'probe-r4a-just': ('agent-r4a/p-just', stems('just-', justified_space_cases)),
    'probe-r4a-leaders': ('agent-r4a/p-leaders', stems('leaders-', tab_leader_cases)),
    'probe-r4a-long': ('agent-r4a/p-long', stems('long-', long_word_cases)),
    'probe-r4a-recap': ('agent-r4a/p-recap', cell_decimal_variant_cases),
    'probe-r4b-p1': ('agent-r4b/p1', stems('p1-', list_start_and_border_cases)),
    'probe-r4b-p2': ('agent-r4b/p2', stems('p2-', list_restart_cases)),
    'probe-r4b-p3': ('agent-r4b/p3', stems('p3-', table_and_label_cases)),
    'probe-r4b-p4': ('agent-r4b/p4', stems('p4-', border_style_cases)),
    'probe-r4b-p5': ('agent-r4b/p5', stems('p5-', percent_width_cases)),
    'probe-tabs-justtab': ('agent-tabs/p-justtab', justified_tab_cases),
    'probe-tabs-linenum': ('agent-tabs/p-linenum', column_line_number_cases),
    'probe-tabs-ordinal': ('agent-tabs/p-ordinal', ordinal_cases),
    'probe-tabs-reflow': ('agent-tabs/p-reflow', tab_reflow_cases),
    'probe-tabs-righttab': ('agent-tabs/p-righttab', right_tab_cases),
    'probe-tabs-shrink': ('agent-tabs/p-shrink', shrink_cases),
    'probe-tabs-shrink2': ('agent-tabs/p-shrink2', shrink_word_cases),
    'probe-text-breakops': ('agent-text/p-breakops', break_opportunity_cases),
    'probe-text-dist': ('agent-text/p-dist', distribute_cases),
    'probe-text-dist2': ('agent-text/p-dist2', distribute_last_line_cases),
    'probe-text-dist3': ('agent-text/p-dist3', distribute_step_cases),
    'probe-text-dist4': ('agent-text/p-dist4', distribute_font_cases),
    'probe-w3-borders': ('agent-w3/w3-borders', stems('w3-border-', paragraph_border_cases)),
    'probe-w3-furniture': ('agent-w3/w3-furniture', stems('w3-furniture-', furniture_cases)),
    'probe-w3-lists': ('agent-w3/w3-lists', stems('w3-list-', list_detail_cases)),
    'probe-w3-spacing': ('agent-w3/w3-spacing', stems('w3-spacing-', paragraph_spacing_cases)),
    'probe-w3-tables': ('agent-w3/w3-tables', stems('w3-table-', table_geometry_cases)),
    'probe-w3-text': ('agent-w3/w3-text', stems('w3-text-', text_boundary_cases)),
    'probe-w5-cjk': ('agent-w5/w5-cjk', stems('w5-cjk-', japanese_text_cases)),
    'probe-w5-floattables': ('agent-w5/w5-floattables', stems('w5-floattables-', floating_table_cases)),
    'probe-w5-mixed': ('agent-w5/w5-mixed', stems('w5-mixed-', business_document_cases)),
    'probe-w5-nested': ('agent-w5/w5-nested', stems('w5-nested-', nested_table_cases)),
    'probe-w5-sections': ('agent-w5/w5-sections', stems('w5-sections-', section_cases)),
    'probe-w5-styles': ('agent-w5/w5-styles', stems('w5-styles-', style_cases)),
    'probe-w5-tablepages': ('agent-w5/w5-tablepages', stems('w5-tablepages-', page_table_cases)),
    'probe-w6-autofit': ('agent-w6/w6-autofit', stems('w6-autofit-', autofit_table_cases)),
    'probe-w6-compat': ('agent-w6/w6-compat', stems('w6-compat-', compatibility_cases)),
    'probe-w6-fields': ('agent-w6/w6-fields', stems('w6-fields-', field_result_cases)),
    'probe-w6-linebreaks': ('agent-w6/w6-linebreaks', stems('w6-linebreaks-', latin_line_break_cases)),
    'probe-w6-mixed': ('agent-w6/w6-mixed', stems('w6-mixed-', office_document_cases)),
    'probe-w6-notes': ('agent-w6/w6-notes', stems('w6-notes-', note_layout_cases)),
    'probe-w6-revisions-final': ('agent-w6/w6-revisions-final', stems('w6-revisions-final-', tracked_change_cases)),
    'probe-w6-revisions-original': ('agent-w6/w6-revisions-original', stems('w6-revisions-original-', tracked_change_cases)),
    'probe-w6-sdt': ('agent-w6/w6-sdt', stems('w6-sdt-', content_control_cases)),
}
SOURCES = {cohort: folder for cohort, (folder, _) in COHORTS.items()}

# A case label that would make a fixture name of 100 characters, and its short form.
LONG_LABEL, SHORT_LABEL = 'donotusehtmlparagraphautospacing-plain-spacing', 'donotusehtmlparagraphautospacing-plain'


def fixture_name(cohort, stem):
    """Name a fixture after its cohort and the file stem of its first capture."""
    for lead in ('word-windows-', 'probe-'):
        if stem.startswith(lead):
            stem = stem[len(lead):]
    return f'{PREFIX}{cohort}-{stem.lower().replace(LONG_LABEL, SHORT_LABEL)}'


def originals(cohort):
    """Yield (fixture name, original file stem, parts) for one cohort."""
    for stem, parts in COHORTS[cohort][1]():
        yield fixture_name(cohort, stem), stem, parts


def cases(cohort):
    for name, _, parts in originals(cohort):
        yield name, parts


# Fixture name -> (folder of the first capture, original file stem).
ORIGINAL = {name: (SOURCES[cohort], stem) for cohort in COHORTS for name, stem, _ in originals(cohort)}


def write(path, parts):
    """Write one document. Parts that carry the entry times of their capture
    are packed as that capture was, at the default level."""
    if not isinstance(parts, Captured):
        return write_parts(path, parts)
    with ZipFile(path, 'w', compression=ZIP_DEFLATED) as archive:
        for (name, data), time in zip(parts.items(), parts.times):
            archive.writestr(ZipInfo(name, time), data.encode('utf-8'), ZIP_DEFLATED)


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
