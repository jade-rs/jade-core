"""Build the parts of the wave-6 Windows Word layout probes of round 116.

Autofit tables, fields, tracked changes, content controls, notes, Latin line
breaking, compatibility settings and business documents. Each generator
yields (case name, parts); generate_windows_layout_probe_cases registers them
as cohorts and writes the documents.
"""
from generate_windows_layout_document_cases import (
    ADVANCES, ARIAL, BUSINESS, CANT, CLAUSES, COURIER, FULL, HEADER, KEEP, PAGE, TAB, TABSTOP, attrs, brk, cell_margins,
    cite, cols, cs, cstyle, ind, jc, lvl, measured, normal, note, num, numbering, pp, pstyle, sect, sentences, size,
    spacing, stories, style, swap, table_borders, tabs, tbl, tc, text, tp, tr)
from generate_windows_layout_feature_cases import CONTENT, REL, W, field, lines, package, para, reference, run, words

BR = '<w:r><w:br/></w:r>'
SUPER = '<w:vertAlign w:val="superscript"/>'
BOLD = '<w:b/>'


# --- autofit tables

def cell(content, spec, properties=''):
    """A cell; `spec` is 0 for automatic, a number of twips, or '50%'."""
    if isinstance(spec, str):
        return tc(content, round(float(spec[:-1]) * 50), properties, 'pct')
    return tc(content, spec, properties, 'dxa' if spec else 'auto')


def auto(contents, specs=None, *, grid=None, width=0, extra=(), ends=True, **options):
    """An autofit table: rows of contents, then a row that shows each
    column's right edge with a right aligned digit."""
    count = len(contents)
    specs = specs or (0,) * count
    grid = grid or (FULL // count,) * count
    rows = ''.join(tr(''.join(cell(c, s) for c, s in zip(r, specs))) for r in (contents, *extra))
    if ends:
        rows += tr(''.join(cell(para(str(i + 1), jc('right')), s) for i, s in enumerate(specs)))
    if isinstance(width, str):
        width = attrs('tblW', w=round(float(width[:-1]) * 50), type='pct')
    else:
        width = attrs('tblW', w=width, type='dxa' if width else 'auto')
    options.setdefault('layout', '')
    return tbl(rows, grid, width=width, **options)


def tables(*items):
    """Each (label, table) with a paragraph before it."""
    return package(''.join(para(f'{i}. {label}') + table for i, (label, table) in enumerate(items, 1)) + para('End'))


LONG = 'Incomprehensibilities'


def autofit_table_cases():
    w = text
    yield 'auto-short', tables(*(
        (f'Short {n}', auto([f'{"ABCD"[i]}{"m" * ((i * 3 + n) % 7)}' for i in range(n)])) for n in (1, 2, 3, 4)),
        ('Medium', auto([w('A', 3), w('B', 8, 2), w('C', 1)])), ('Empty', auto(['A', '<w:p/>', 'C'])))
    yield 'auto-long-two', tables(*((f'Words {a} {b}', auto([w('A', a), w('B', b, 3)])) for a, b in (
        (10, 10), (1, 30), (5, 30), (10, 30), (20, 30), (30, 30), (30, 60), (12, 120), (40, 2))))
    yield 'auto-long-three', tables(*((f'Words {a} {b} {c}', auto([w('A', a), w('B', b, 3), w('C', c, 5)])) for a, b, c in (
        (1, 1, 40), (2, 10, 40), (10, 20, 40), (30, 30, 30), (40, 80, 20), (3, 3, 100), (7, 9, 8))))
    yield 'auto-long-four', tables(*((f'Words {t}', auto([w('ABCD'[i], n, i) for i, n in enumerate(t)])) for t in (
        (1, 5, 10, 40), (40, 1, 1, 40), (20, 20, 20, 20), (60, 30, 15, 7), (0, 0, 0, 90))))
    yield 'auto-long-words', tables(
        ('One word', auto(['A' + LONG, w('B', 40)])), ('Two words', auto(['A' + LONG * 2, w('B', 40)])),
        ('Three words', auto(['A' + LONG * 2, 'B' + LONG * 2])), ('Overlong', auto(['A' + LONG * 5, w('B', 10)])),
        ('Both overlong', auto(['A' + LONG * 4, 'B' + LONG * 3])),
        ('Mixed', auto([w('A', 20) + ' ' + LONG, w('B', 20), w('C', 20)])))
    yield 'dxa-against-minimum', tables(*(
        (f'Preferred {p}', auto(['A' + LONG, w('B', 6), w('C', 2)], p)) for p in (
            (500, 3000, 1500), (1000, 1000, 1000), (3000, 500, 500), (300, 300, 300), (1500, 5000, 2860), (1000, 7000, 1360))))
    yield 'dxa-over-text-width', tables(*(
        (f'Preferred {p}', auto([w('A', 4), w('B', 12, 2), w('C', 30, 4)], p)) for p in (
            (4000, 4000, 4000), (2000, 4000, 8000), (8000, 4000, 2000), (3120, 3120, 3400), (9360, 9360, 9360))))
    yield 'dxa-under-text-width', tables(*(
        (f'Preferred {p}', auto([w('A', 4), w('B', 12, 2), w('C', 30, 4)], p)) for p in (
            (2000, 2000, 2000), (800, 1600, 2400), (1500, 900, 1200), (3120, 3120, 3120))))
    yield 'percent-cells', tables(*(
        (f'Cells {p} table {t}', auto([w('A', 4), w('B', 12, 2), w('C', 8, 4)], p, width=t)) for p, t in (
            (('20%', '30%', '50%'), 0), (('20%', '30%', '50%'), '100%'), (('20%', '30%', '50%'), 6000),
            (('10%', '20%', '30%'), 0), (('10%', '20%', '30%'), '100%'), (('40%', '50%', '60%'), 0),
            (('5%', '5%', '90%'), '60%'))))
    yield 'one-auto-column', tables(*(
        (f'{p} table {t}', auto([w('A', 3), w('B', n, 2), w('C', 5, 4)], p, width=t)) for p, n, t in (
            ((2000, 0, 2000), 3, 0), ((2000, 0, 2000), 60, 0), ((2000, 0, 2000), 3, 9360), ((2000, 0, 2000), 3, '100%'),
            ((0, 2000, 2000), 30, 0), ((0, 0, 2000), 30, 0), ((0, 0, 2000), 30, 7000), ((4000, 0, 4000), 60, 0),
            ((5000, 0, 4500), 60, 0))))
    yield 'percent-and-auto', tables(*(
        (f'{p} table {t}', auto([w('A', 3), w('B', n, 2), w('C', 5, 4)], p, width=t)) for p, n, t in (
            (('25%', 0, 0), 3, 0), (('25%', 0, 0), 40, 0), (('25%', 0, 0), 3, '100%'), (('25%', 2000, 0), 20, '100%'),
            (('25%', 2000, 3000), 20, 0), (('50%', 0, '40%'), 40, 0))))
    yield 'table-width', tables(*(
        (f'Table {t}', auto([w('A', a), w('B', b, 2), w('C', c, 4)], width=t)) for t, a, b, c in (
            (3000, 1, 2, 12), (6000, 1, 2, 12), (9360, 1, 2, 3), (9360, 1, 1, 1), (12000, 1, 8, 20), ('50%', 2, 10, 20),
            ('100%', 1, 2, 3), ('120%', 1, 8, 20), (1000, 1, 2, 3))))
    span = attrs('gridSpan', val=2)

    def spanned(first, second, specs=(0, 0, 0)):
        third = ''.join(cell(v, s) for v, s in zip(('A', w('B', 1), w('C', 2)), specs))
        return tbl(tr(cell(first, 0, span) + cell('Last', 0)) + tr(cell('Head', 0) + cell(second, 0, span)) + tr(third)
                   + tr(''.join(cell(para(str(i + 1), jc('right')), s) for i, s in enumerate(specs))), (3120,) * 3, layout='')

    yield 'grid-span', tables(
        ('Short spans', spanned('S', 'T')), ('First long', spanned(w('S', 9), 'T')), ('Second long', spanned('S', w('T', 9, 3))),
        ('Both long', spanned(w('S', 30), w('T', 20, 3))), ('Long word', spanned('S' + LONG * 2, 'T')),
        ('Fixed under', spanned(w('S', 9), 'T', (1000, 1500, 0))))
    yield 'grid-hints', tables(*(
        (f'Grid {g}', auto([w('A', 2), w('B', 12, 2), w('C', 20, 4)], grid=g)) for g in (
            (3120, 3120, 3120), (1000, 1000, 7360), (7360, 1000, 1000), (500, 500, 500), (0, 0, 0))))
    yield 'margins-and-borders', tables(*(
        (f'Option {i}', auto([w('A', 2), w('B', 12, 2), w('C', 20, 4)], **o)) for i, o in enumerate((
            dict(margins=cell_margins(0, 0, 0, 0)), dict(margins=cell_margins(0, 300, 0, 500)), dict(borders=''),
            dict(borders=table_borders(24)), dict(indent='<w:tblInd w:w="1440" w:type="dxa"/>'), dict(align=jc('center')),
            dict(cell_spacing='<w:tblCellSpacing w:w="60" w:type="dxa"/>')))))
    indented = [para(w('A', 2), ind(left=720)), para(w('B', 4, 2), ind(left=360, right=720)),
                para(w('C', 1), ind(firstLine=500)) + para('C second paragraph is longer')]
    yield 'paragraph-content', tables(
        ('Indents', auto(indented)),
        ('Breaks', auto([para(run('A one') + BR + run('longer line two')), para(run('B') + TAB + run('tab')), 'C'])),
        ('Hyphens', auto(['A well-known-hyphenated-word ' + words(20), 'B and/or/neither ' + words(20, 3),
                          'C no\u00a0break\u00a0spaces ' + words(20, 5)])),
        ('Sizes', auto([para(run('A large ', size(48)) + run(words(10))), para(run('B bold ' + words(10), BOLD)),
                        para(run('C ' + words(10), ARIAL))])))
    varied = [[w('A', 1), w('B', 2), w('C', 25)], [w('D', 12), w('E', 1), w('F', 2)], [w('G', 3), w('H' + LONG, 9), 'I']]
    yield 'many-rows', tables(
        ('Rows', auto(varied[0], extra=varied[1:])),
        ('Mixed widths', tbl(tr(cell('A', 1000) + cell(w('B', 3), 3000)) + tr(cell(w('C', 3), 2500) + cell('D', 1200))
                             + tr(cell('E', 0) + cell('F', 0)), (4680, 4680), layout='')))

    # Follow-ups: wide tables with little content, the greatest width a
    # paragraph asks for, percentages without a table width, and minimums that
    # do not fit.
    three = lambda counts, specs=None, t=0: (f'Words {counts} cells {specs} table {t}',
                                             auto([w('ABCD'[i], n, i) for i, n in enumerate(counts)], specs, width=t))
    yield 'expand-auto', tables(*(three(c, None, t) for c, t in (
        ((1, 2, 3), 9360), ((0, 0, 0), 9360), ((3, 3, 3), 9360), ((0, 0, 8), 9360), ((1, 9, 1), 9360), ((1, 9, 1), '100%'),
        ((0, 1, 2, 4), 9360), ((1, 6), 8000), ((4, 12), 9360))))
    yield 'expand-preferred', tables(*(three(c, p, 9360) for c, p in (
        ((1, 1, 1), (1000, 2000, 3000)), ((1, 1, 1), (2000, 2000, 2000)), ((1, 5, 1), (1000, 2000, 3000)), ((1, 1, 1), (1000, 2000, 0)),
        ((1, 1, 1), (1000, 0, 0)), ((3, 20, 3), (1000, 0, 0)), ((1, 1, 1), ('10%', 2000, 3000)), ((1, 1, 1), ('10%', '20%', 2000)),
        ((1, 1, 1), ('10%', '20%', 0)))))
    yield 'greatest-maximum', tables(*(three((4, n)) for n in (40, 50, 55, 60, 65, 70, 80, 150, 300)))
    yield 'percent-auto-table', tables(*(three(c, p) for c, p in (
        ((0, 0), ('50%', '50%')), ((1, 0), ('20%', '80%')), ((1, 0), ('25%', 0)), ((1, 1, 1), ('25%', 0, 0)), ((0, 3, 1), ('10%', 0, 0)),
        ((1, 1, 1), ('10%', '20%', '30%')), ((1, 1, 1), ('25%', 1000, 2000)), ((1, 1, 1), ('25%', 1000, 0)), ((2, 2), ('100%', 0)))))
    words_of = lambda *counts: auto([f'{"ABCD"[i]}{LONG * n}' if n else f'{"ABCD"[i]} alpha beta' for i, n in enumerate(counts)])
    yield 'minimum-overflow', tables(*((f'Long {c}', words_of(*c)) for c in (
        (3, 2), (4, 1), (5, 0), (5, 1), (5, 5), (6, 4), (2, 2, 1), (4, 1, 0), (3, 3, 0), (2, 1, 1, 1))))
    yield 'preferred-and-long', tables(*(three(c, p) for c, p in (
        ((3, 3, 3), (2000, 0, 2000)), ((3, 60, 5), (2000, 0, 2000)), ((30, 30, 5), (0, 0, 2000)), ((30, 5, 30), (4000, 4000, 0)),
        ((30, 5, 30), (5000, 5000, 0)), ((30, 5, 30), ('50%', 4000, 0)), ((30, 5, 30), ('50%', 6000, 0)), ((9, 9, 9), ('60%', '60%', 0)))))


# --- fields

def char(kind):
    return f'<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>'


def instr(code):
    return f'<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>'


def fld(code, result):
    """A complex field; `code` and `result` may hold runs."""
    code = code if code.startswith('<') else instr(code)
    result = result if result.startswith('<') else run(result)
    return char('begin') + code + char('separate') + result + char('end')


def mark(index, name, content):
    return f'<w:bookmarkStart w:id="{index}" w:name="{name}"/>{content}<w:bookmarkEnd w:id="{index}"/>'


def linkto(anchor, content):
    return f'<w:hyperlink w:anchor="{anchor}" w:history="1">{content}</w:hyperlink>'


def field_result_cases():
    foot = stories(header1=para(run('Report') + TAB + run('Section ') + fld('SECTION', '1') + TAB + fld('PAGE', '1'),
                                tabs(('center', 4680), ('right', 9360))),
                   footer1=para(run('Page ') + fld('PAGE \\* MERGEFORMAT', '1') + run(' of ') + fld('NUMPAGES', '9'), jc('center')))
    refs = reference('header', 'header1') + reference('footer', 'footer1')
    body = para(run('This is page ') + fld('PAGE', '7') + run(' of ') + fld('NUMPAGES', '7') + run(' pages. ' + words(30)))
    yield 'page-numpages', package(body + lines(44) + body + lines(44, 'More') + body, sect(references=refs), stories=foot)
    kinds = ('roman', 'ROMAN', 'alphabetic', 'ALPHABETIC', 'Ordinal', 'CardText', 'OrdText', 'Arabic')
    yield 'page-formats', package(''.join(
        para(run(f'{f}: ') + fld(f'PAGE \\* {f}', 'x') + run(' then ' + words(6, i))) + (para(PAGE) if i % 3 == 2 else '')
        for i, f in enumerate(kinds)))
    titles = ['Introduction', 'Scope of the work and the responsibilities', 'Delivery', 'Acceptance', 'Payment terms', 'Warranty']
    stops = tabs(('right', 9350, 'dot'))
    toc_styles = (BUSINESS + ''.join(
        pstyle(f'TOC{i}', title=f'toc {i}', ppr=pp(tabs=stops, spacing=spacing(after=after), ind=ind(left=left)))
        for i, after, left in ((1, 100, 0), (2, 60, 240), (3, 0, 480)))
        + cstyle('Hyperlink', '<w:color w:val="0563C1"/><w:u w:val="single"/>'))

    def entry(i, link):
        inner = (run(titles[i], cs('Hyperlink') if link else '') + TAB + fld(f'PAGEREF _Toc{i} \\h', str(i * 7 + 1)))
        start = char('begin') + instr('TOC \\o "1-3" \\h \\z \\u') + char('separate') if i == 0 else ''
        return para(start + (linkto(f'_Toc{i}', inner) if link else inner) + (char('end') if i == 5 else ''),
                    style(f'TOC{1 + i % 3}'))

    heads = ''.join(para(mark(i + 1, f'_Toc{i}', run(t)), style(f'Heading{1 + i % 3}')) + tp('Text', 40, i)
                    for i, t in enumerate(titles))
    for name, link in (('toc-hyperlinks', True), ('toc-plain', False)):
        toc = ''.join(entry(i, link) for i in range(6))
        yield name, package(para('Contents', style('Title')) + toc + heads, styles=toc_styles)
    numbered = ''.join(
        para((char('begin') + instr('TOC \\o "1-1"') + char('separate') if i == 0 else '') + run(f'{i + 1}.') + TAB + run(t)
             + TAB + fld(f'PAGEREF _Toc{i} \\h', str(i * 45 + 3)) + (char('end') if i == 5 else ''),
             pp(style=style('TOC1'), tabs=tabs(('left', 480), ('right', 9350, 'dot')))) for i, t in enumerate(titles))
    yield 'toc-numbered', package(numbered + heads, styles=toc_styles)
    long = ['Responsibilities ' + words(n, n) for n in (9, 10, 11, 12, 14, 24)]
    yield 'toc-long-entries', package(''.join(
        para(run(t) + TAB + run(str(i * 33 + 2)), pp(tabs=stops, ind=ind(left=240, right=720)))
        + para(run(t) + TAB + run(str(i * 33 + 2)), stops) for i, t in enumerate(long)))
    caption = pstyle('Caption', title='caption', ppr=spacing(before=120, after=200), rpr=BOLD + size(20))
    captions = ''.join(
        tp('Body', 30, i) + para(mark(i + 1, f'_Ref{i}', run('Figure ') + fld('SEQ Figure \\* ARABIC', str(i + 1)))
                                 + run(': ' + words(5 + i * 6, i)), style('Caption')) for i in range(4))
    yield 'seq-captions', package(captions + para(
        run('As shown in ') + fld('REF _Ref1 \\h', 'Figure 2') + run(' and ') + fld('REF _Ref3 \\h', 'Figure 4')
        + run(', ' + words(30))), styles=caption)
    vanished = lambda content: f'<w:r><w:rPr><w:vanish/></w:rPr>{content}</w:r>'
    yield 'hidden-codes', package(
        para(run('Before ') + char('begin') + instr('XE "Entry text that is never shown"') + char('end') + run('after ' + words(20)))
        + para(run('Empty ') + char('begin') + instr('QUOTE ""') + char('separate') + char('end') + run('result ' + words(20)))
        + para(run('Hidden ') + vanished('<w:fldChar w:fldCharType="begin"/>')
               + vanished('<w:instrText xml:space="preserve"> TC "Hidden" </w:instrText>')
               + vanished('<w:fldChar w:fldCharType="end"/>') + run('entry ' + words(20)))
        + para(char('begin') + instr('XE "Only"') + char('end')) + para('Last'))
    nested = instr('IF') + fld('DOCPROPERTY Kind', 'Draft') + instr('= "Draft" "Yes" "No"')
    yield 'nested', package(
        para(run('Nested ') + fld(nested, 'Yes') + run(' then ' + words(20)))
        + para(run('Result holds ') + fld('QUOTE "x"', run('outer ') + fld('REF a', 'inner result') + run(' outer'))
               + run(' ' + words(20))) + para('Last'))
    spread = (para(run('Lead ') + char('begin') + instr('INCLUDETEXT "x.docx"') + char('separate') + run('First part ' + words(25)))
              + tp('Middle part', 30, 4, spacing=spacing(before=120, after=240), jc=jc('both'))
              + para(run('Final part ' + words(8, 6)) + char('end') + run(' and after the field ' + words(20, 2))))
    yield 'result-spans-paragraphs', package(spread + para('Last'))
    yield 'formatted-results', package(''.join(
        para(run(f'Case {i} ') + fld('REF x', run('styled result ' + words(4, i), p) + run(' rest')) + run(' ' + words(20, i)))
        for i, p in enumerate((BOLD, ARIAL, size(32), '<w:i/><w:u w:val="single"/>', '<w:caps/>'))))
    form = ('<w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="Text1"/><w:enabled/><w:textInput/></w:ffData>'
            '</w:fldChar></w:r>')
    yield 'form-text', package(
        para(run('Typed ') + form + instr('FORMTEXT') + char('separate') + run('typed value') + char('end') + run(' after ' + words(20)))
        + para(run('Five spaces ') + form.replace('Text1', 'Text2') + instr('FORMTEXT') + char('separate') + run('\u2002' * 5)
               + char('end') + run(' after ' + words(20))))

    # Follow-ups: results that are no longer current, page numbers that are,
    # and the same paragraph on three pages.
    codes = ('PAGE', 'NUMPAGES', 'SECTION', 'SECTIONPAGES', 'PAGEREF Here', 'REF Here', 'SEQ Table', 'QUOTE "other"', '= 2 + 3',
             'IF 1 = 1 "yes" "no"', 'AUTHOR', 'TITLE', 'FILENAME', 'NUMWORDS', 'DOCPROPERTY Title', 'STYLEREF "Normal"',
             'HYPERLINK "http://www.example.com"', 'MERGEFIELD Name', 'SYMBOL 65', 'EQ \\f(1,2)')
    stale = para(mark(1, 'Here', run('Marked'))) + ''.join(
        para(run(f'Row {i:02d} before ') + fld(code, f'cached {i}') + run(' after')) for i, code in enumerate(codes))
    yield 'stale-results', package(stale)
    yield 'stale-simple-fields', package(stale.split('</w:p>')[0] + '</w:p>' + ''.join(
        para(run(f'Row {i:02d} before ') + attrs('fldSimple', instr=f' {code} '.replace('"', '&quot;'))[:-2] + '>' + run(f'cached {i}')
             + '</w:fldSimple>' + run(' after')) for i, code in enumerate(codes)))
    here = lambda n: para(run('This is page ') + fld('PAGE', str(n)) + run(' and the words are always the same'))
    yield 'page-repeated-paragraph', package(here(1) + para(PAGE) + here(2) + para(PAGE) + here(3))
    current = ''.join(entry(i, True).replace(f'<w:t xml:space="preserve">{i * 7 + 1}</w:t>', f'<w:t xml:space="preserve">{i + 1}</w:t>')
                      for i in range(6))
    paged = ''.join(para((PAGE if i else '') + mark(i + 1, f'_Toc{i}', run(t)), style(f'Heading{1 + i % 3}'))
                    for i, t in enumerate(titles))
    yield 'toc-current', package(para('Contents', style('Title')) + current + paged, styles=toc_styles)


# --- revisions

WHO = 'w:author="Reviewer" w:date="2025-03-03T10:00:00Z"'


def ins(content, index=1):
    return f'<w:ins w:id="{index}" {WHO}>{content}</w:ins>'


def dele(content, index=2):
    return f'<w:del w:id="{index}" {WHO}><w:r><w:delText xml:space="preserve">{content}</w:delText></w:r></w:del>'


def marked(kind, index=3):
    return f'<w:rPr><w:{kind} w:id="{index}" {WHO}/></w:rPr>'


def with_comments(parts, *contents):
    parts = dict(parts)
    parts['word/comments.xml'] = f'<w:comments xmlns:w="{W}">' + ''.join(
        f'<w:comment w:id="{i}" {WHO} w:initials="R">{para(c)}</w:comment>' for i, c in enumerate(contents)) + '</w:comments>'
    parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace(
        '</Types>', f'<Override PartName="/word/comments.xml" ContentType="{CONTENT}comments+xml"/></Types>')
    parts['word/_rels/document.xml.rels'] = parts['word/_rels/document.xml.rels'].replace(
        '</Relationships>', f'<Relationship Id="rIdComments" Type="{REL}comments" Target="comments.xml"/></Relationships>')
    return parts


def commented(index, content):
    return (f'<w:commentRangeStart w:id="{index}"/>{content}<w:commentRangeEnd w:id="{index}"/>'
            f'<w:r><w:commentReference w:id="{index}"/></w:r>')


def tracked_change_cases():
    yield 'insert-runs', package(''.join(
        para(run(f'Para {i} ' + words(14, i) + ' ') + ins(run('inserted ' + words(6, i + 2) + ' '), i + 1) + run(words(20, i + 4)))
        for i in range(5)))
    yield 'delete-runs', package(''.join(
        para(run(f'Para {i} ' + words(14, i) + ' ') + dele('deleted ' + words(6, i + 2) + ' ', i + 1) + run(words(20, i + 4)))
        for i in range(5)))
    yield 'replace-runs', package(''.join(
        para(run(f'Para {i} ' + words(6, i) + ' ') + dele('old words ', i * 2 + 1) + ins(run('new text '), i * 2 + 2)
             + run(words(24, i + 4)), jc('both')) for i in range(5)))
    yield 'inserted-paragraph-mark', package(
        tp('First', 12) + para(run('Split here ' + words(5)), marked('ins')) + tp('Rest', 20, 3, spacing=spacing(before=200))
        + para('Last'))
    yield 'deleted-paragraph-mark', package(
        tp('First', 12) + para(run('Joined ' + words(5)), spacing(after=300) + marked('del')) + tp('Rest', 20, 3, jc=jc('right'))
        + para('Last'))
    yield 'deleted-paragraphs', package(
        tp('First', 12) + ''.join(para(dele(f'Gone {i} ' + words(16, i), i * 2 + 5), marked('del', i * 2 + 6)) for i in range(3))
        + tp('Rest', 20, 3) + para('Last'))
    yield 'inserted-paragraphs', package(
        tp('First', 12) + ''.join(para(ins(run(f'New {i} ' + words(16, i)), i * 2 + 5), marked('ins', i * 2 + 6)) for i in range(3))
        + tp('Rest', 20, 3) + para('Last'))
    item = lambda i: ins(run(f'Item {i}')) if i == 2 else dele(f'Item {i}', 8) if i == 4 else run(f'Item {i}')
    state = {2: marked('ins', 9), 4: marked('del', 10)}
    yield 'numbered-insert-delete', package(''.join(para(item(i), num(0) + state.get(i, '')) for i in range(8)),
                                            numbering=numbering(lvl(0, 'decimal', '%1.')))
    changed = (f'<w:r><w:rPr><w:b/><w:rPrChange w:id="4" {WHO}><w:rPr/></w:rPrChange></w:rPr>'
               '<w:t>Changed to bold here</w:t></w:r>')
    yield 'formatting-change', package(
        para(changed + run(' ' + words(20))) + para(words(20), jc('center') + f'<w:pPrChange w:id="5" {WHO}><w:pPr/></w:pPrChange>')
        + para('Last'))
    yield 'moved-text', package(
        tp('First', 12) + para(f'<w:moveFrom w:id="6" {WHO}>{run("Moved words ")}</w:moveFrom>' + run(words(16)))
        + para(run(words(8)) + f'<w:moveTo w:id="7" {WHO}>{run(" moved words")}</w:moveTo>' + run(' ' + words(14, 3))))
    yield 'deleted-row', package(para('Before') + tbl(''.join(
        tr(tc(para(dele(f'Row {i}', i + 20)) if i == 2 else f'Row {i}', 4680) + tc(text('Cell', 5, i), 4680),
           f'<w:del w:id="{i + 9}" {WHO}/>' if i == 2 else '') for i in range(5)), (4680, 4680)) + para('After'))
    yield 'comment-ranges', with_comments(package(
        para(run('Lead ' + words(10) + ' ') + commented(0, run('commented ' + words(5, 2))) + run(' ' + words(20, 3)))
        + para(commented(1, run('Whole ' + words(30))))), 'A short remark', 'Another remark ' + words(12))


# --- content controls

def sdt(content, kind='', *, tag='Field', placeholder=False):
    show = '<w:showingPlcHdr/>' if placeholder else ''
    return (f'<w:sdt><w:sdtPr><w:alias w:val="{tag}"/><w:tag w:val="{tag}"/>{show}{kind}</w:sdtPr>'
            f'<w:sdtContent>{content}</w:sdtContent></w:sdt>')


TEXT, RICH = '<w:text/>', '<w:richText/>'
GREY = cstyle('PlaceholderText', '<w:color w:val="808080"/>', title='Placeholder Text')


def custom_xml(content):
    return f'<w:customXml w:element="item">{content}</w:customXml>'


def content_control_cases():
    yield 'run-level', package(''.join(
        para(run(f'Para {i} ' + words(8, i) + ' ') + sdt(run('control ' + words(1 + i * 4, i + 2)), TEXT)
             + run(' ' + words(20, i + 3)), jc('both') if i % 2 else '') for i in range(5)))
    yield 'block-level', package(
        tp('Before', 14, spacing=spacing(after=200))
        + sdt(tp('Inside one', 30, 2, spacing=spacing(before=120, after=240)) + tp('Inside two', 30, 5), RICH)
        + tp('After', 20, 3, spacing=spacing(before=200)))
    ctx = dict(spacing=spacing(before=160, after=160), contextual='<w:contextualSpacing/>')
    yield 'block-contextual', package(tp('Before', 5, **ctx) + sdt(tp('Inside', 5, 2, **ctx), RICH)
                                      + sdt(tp('Second', 5, 2, **ctx), RICH) + tp('After', 5, **ctx))
    yield 'block-page-break', package(lines(43) + sdt(tp('Title', 2, **KEEP) + tp('Inside', 60, 5), RICH)
                                      + sdt(lines(20, 'Inner'), RICH) + lines(5, 'After'))
    yield 'cell-content', package(para('Before') + tbl(''.join(
        tr(tc(sdt(para(f'Control {r}'), TEXT), 3120) + tc(para(sdt(run(words(9, r)), TEXT)), 6240)) for r in range(4)),
        (3120, 6240)) + para('After'))
    yield 'cell-level', package(para('Before') + tbl(''.join(
        tr(tc(f'Label {r}', 3120) + sdt(tc(text('Value', 14, r), 6240), TEXT)) for r in range(4)), (3120, 6240)) + para('After'))
    pair = lambda left, right, extra='': tr(tc(left, 3120) + tc(right, 6240), extra)
    yield 'row-level', package(para('Before') + tbl(
        pair('Head', 'Value', HEADER) + sdt(''.join(pair(f'Row {r}', text('Cell', 14, r)) for r in range(3)), RICH)
        + sdt(pair('Single', 'Own control'), RICH) + pair('Total', 'Outside'), (3120, 6240)) + para('After'))
    yield 'table-in-control', package(
        para('Before') + sdt(tbl(pair('One', text('Two', 14)) * 3, (3120, 6240)), RICH) + sdt(para('In control'), RICH) + para('After'))
    locked = '<w:lock w:val="contentLocked"/>'
    glyphs = ''.join(para(sdt(run(g), locked) + run(f' Option {i} ' + words(6, i))) for i, g in enumerate(('[x]', '[ ]', 'X', 'O')))
    yield 'checkbox-text', package(glyphs + tbl(tr(tc(para(sdt(run('X'), locked), jc('center')), 800) + tc('Ticked', 4000)) * 2,
                                                (800, 4000)) + para('After'))
    choose = '<w:dropDownList><w:listItem w:displayText="Alpha" w:value="a"/></w:dropDownList>'
    date = ('<w:date><w:dateFormat w:val="d MMMM yyyy"/><w:lid w:val="en-US"/><w:storeMappedDataAs w:val="dateTime"/>'
            '<w:calendar w:val="gregorian"/></w:date>')
    yield 'placeholders', package(''.join(
        para(run(f'Field {i}: ') + sdt(run('Click or tap here to enter text.', cs('PlaceholderText')), k, placeholder=True)
             + run(' ' + words(14, i))) for i, k in enumerate((TEXT, choose, date, RICH))) + para('After'), styles=GREY)
    yield 'nested-controls', package(sdt(
        para(run('Outer ') + sdt(run('middle ') + sdt(run('inner'), TEXT, tag='C'), RICH, tag='B') + run(' tail ' + words(20)))
        + sdt(tp('Block inner', 20), RICH, tag='D'), RICH, tag='A') + para('After'))
    levels = lvl(0, 'decimal', '%1.') + lvl(1, 'decimal', '%1.%2', indent=ind(left=1440, hanging=720)) + lvl(2, 'lowerLetter', '(%3)')
    items = [tp(f'Item {i}', 16, i, num=num(i % 3)) for i in range(9)]
    yield 'numbered-controls', package(''.join(sdt(p, RICH) if i % 2 else p for i, p in enumerate(items)), numbering=numbering(levels))
    yield 'custom-xml', package(
        custom_xml(tp('Block one', 20) + tp('Block two', 20, 4)) + para(run('Lead ') + custom_xml(run('wrapped words')) + run(' ' + words(20)))
        + tbl(custom_xml(pair('Row', text('Cell', 9))) + tr(custom_xml(tc('Wrapped cell', 3120)) + tc('Plain', 6240)), (3120, 6240)) + para('After'))

    # Follow-ups: which part of the table loses height.
    yield 'row-level-no-header', package(para('Before') + tbl(
        pair('Head', 'Value') + sdt(''.join(pair(f'Row {r}', text('Cell', 4, r)) for r in range(3)), RICH) + pair('Total', 'Outside'),
        (3120, 6240)) + para('After'))
    yield 'row-level-all', package(para('Before') + tbl(sdt(''.join(pair(f'Row {r}', text('Cell', 4, r)) for r in range(5)), RICH),
                                                        (3120, 6240)) + para('After'))
    yield 'row-level-each', package(para('Before') + tbl(''.join(sdt(pair(f'Row {r}', text('Cell', 4, r)), RICH) for r in range(5)),
                                                         (3120, 6240)) + para('After'))
    for name, sizes in (('one', (0, 1, 0)), ('two', (0, 2, 0)), ('two-groups', (0, 2, 2, 0)), ('two-first', (2, 0)), ('two-last', (0, 2)),
                        ('cells-empty', (0, 2, 0))):
        rows = ''
        for i, n in enumerate(sizes):
            group = ''.join(pair(f'Row {i}{k}', text('Cell', 4, i + k)) for k in range(n or 2))
            rows += sdt(group, RICH) if n else group
        table = tbl(rows, (3120, 6240), borders='' if name == 'cells-empty' else None)
        yield f'row-level-group-{name.replace("cells-empty", "no-borders")}', package(para('Before') + table + para('After'))


# --- notes

def fnote(index, content, kind='footnote', custom=''):
    anchor = run(custom, SUPER) if custom else f'<w:r><w:rPr>{SUPER}</w:rPr><w:{kind}Ref/></w:r>'
    return f'<w:{kind} w:id="{index}">{para(anchor + run(" " + content))}</w:{kind}>'


def ref(index, kind='footnote', custom=''):
    follows = ' w:customMarkFollows="1"' if custom else ''
    return (f'<w:r><w:rPr>{SUPER}</w:rPr><w:{kind}Reference{follows} w:id="{index}"/>'
            f'{f"<w:t>{custom}</w:t>" if custom else ""}</w:r>')


def fnotes(*contents, kind='footnote'):
    return {kind + 's': ''.join(fnote(i + 2, c, kind) for i, c in enumerate(contents))}


def note_layout_cases():
    anchor = para(run('Anchor ' + words(8)) + ref(2))
    yield 'long-continues', package(lines(34) + anchor + lines(40, 'After'), notes=fnotes('Long note ' + words(330)))
    yield 'long-over-three-pages', package(lines(20) + anchor + lines(60, 'After'), notes=fnotes('Very long note ' + words(1100)))
    yield 'two-long-notes', package(lines(30) + para(run('First ') + ref(2) + run(' second ') + ref(3)) + lines(50, 'After'),
                                    notes=fnotes('One ' + words(150), 'Two ' + words(260, 3)))
    for count in (39, 40, 41, 42):
        yield f'several-on-line-{count}', package(
            lines(count) + para(''.join(run(f'mark {i}') + ref(i + 2) + run(' ') for i in range(4)) + run(words(20)))
            + lines(10, 'After'), notes=fnotes(*(f'Note {i} ' + words(4 + i * 5, i) for i in range(4))))
    rows = ''.join(tr(tc(para(run(f'Row {r}') + ref(r + 2)), 3120) + tc(text('Cell', 25, r), 6240)) for r in range(14))
    yield 'in-table', package(lines(25) + tbl(rows, (3120, 6240)) + lines(5, 'After'),
                              notes=fnotes(*(f'Table note {r} ' + words(12, r) for r in range(14))))
    tall = tr(tc(para(run('Tall ' + words(200)) + ref(2) + run(' ' + words(200, 3)) + ref(3)), 5000)
              + tc(para(run('Side') + ref(4)), 4360))
    yield 'in-split-row', package(lines(25) + tbl(tall, (5000, 4360)) + lines(5, 'After'),
                                  notes=fnotes('One ' + words(20), 'Two ' + words(20, 2), 'Side ' + words(20, 4)))
    cited = lambda order: ''.join(para(run(f'Para {i} ' + words(20, i)) + ref(i + 2, 'endnote')) for i in order)
    end_notes = fnotes(*(f'Endnote {i} ' + words(14, i) for i in range(6)), kind='endnote')
    old, new = '<w:endnotePr><w:endnote ', '<w:endnotePr><w:pos w:val="sectEnd"/><w:endnote '
    yield 'endnotes-document-end', package(cited(range(6)) + lines(12), notes=end_notes)
    two = package(cited(range(3)) + brk(kind='nextPage') + cited(range(3, 6)), notes=end_notes)
    yield 'endnotes-two-sections', two
    yield 'endnotes-section-end', swap(two, old, new, 'word/settings.xml')
    restart = '<w:endnotePr><w:numFmt w:val="decimal"/><w:numRestart w:val="eachSect"/></w:endnotePr>'
    both = package(cited(range(3)) + brk(notes=restart) + cited(range(3, 6)), sect(notes=restart), notes=end_notes)
    yield 'endnotes-section-end-restart', swap(both, old, new, 'word/settings.xml')
    custom = ('*', '', '\u2020', '', '(a)')
    stars = {'footnotes': ''.join(fnote(i + 2, f'Marked {i} ' + words(8, i), custom=c) for i, c in enumerate(custom))}
    yield 'custom-marks-mixed', package(''.join(
        para(run(text('Para', 12, i)) + ref(i + 2, custom=c) + run(' ' + words(16, i))) for i, c in enumerate(custom)), notes=stars)
    for name in ('eachPage', 'eachSect'):
        pr = f'<w:footnotePr><w:numRestart w:val="{name}"/></w:footnotePr>'
        pages = [lines(20, f'Part {k}') + ''.join(para(run(f'P{k} ') + ref(k * 3 + i + 2) + run(' ' + words(9, i))) for i in range(3))
                 for k in range(3)]
        yield f'restart-{name.lower()}', package(pages[0] + para(PAGE) + pages[1] + brk(notes=pr) + pages[2], sect(notes=pr),
                                                 notes=fnotes(*(f'Note {i} ' + words(6, i) for i in range(9))))
    plain = package(anchor + lines(30), notes=fnotes('Short note'))
    rule = '<w:p><w:r><w:separator/></w:r></w:p>'
    for name, put in (('text', para('Notes to the text', jc('center'))), ('empty', '<w:p/>'),
                      ('spacing', para('<w:r><w:separator/></w:r>', spacing(before=200, after=300)))):
        yield f'separator-{name}', swap(plain, rule, put, 'word/footnotes.xml')
    cont = package(lines(34) + anchor + lines(30, 'After'), notes=fnotes('Long note ' + words(330)))
    yield 'continuation-separator-text', swap(cont, '<w:p><w:r><w:continuationSeparator/></w:r></w:p>',
                                              para('Continued from the page before') + para('second line'), 'word/footnotes.xml')

    # Follow-ups: the last of several notes on a line is long enough to split.
    for count in (37, 38, 39, 40, 41):
        for length, size_of in (('one-line', (4, 4, 4, 4)), ('long-last', (4, 4, 4, 90)), ('long-second', (4, 90, 4, 4))):
            yield f'shared-line-{length}-{count}', package(
                lines(count) + para(''.join(run(f'mark {i}') + ref(i + 2) + run(' ') for i in range(4))) + lines(10, 'After'),
                notes=fnotes(*(f'Note {i} ' + words(n, i) for i, n in enumerate(size_of))))


# --- Latin line breaking

def ladder(middle, properties='', steps=12, tail=14):
    """The same text pushed right two letters at a time so that each place in
    `middle` meets the line end."""
    return ''.join(para(run(words(10, 1) + ' ' + 'l' * (i * 2 + 1) + ' ' + middle + ' ' + words(tail, i)), properties)
                   for i in range(steps))


BREAKS = (
    ('slashes', 'input/output/error/either or/and'),
    ('url', 'http://www.example.com/path/page.html?item=12&size=large#top'),
    ('email-path', 'first.last@example.com C:\\Folder\\Sub\\File.txt'),
    ('hyphen-runs', 'state-of-the-art--well---known -minus a- b'),
    ('dashes', 'one\u2013two\u2014three \u2013 four \u2014 five\u2014\u2014six 1990\u20131995'),
    ('units', '25 kg 10% 100\u00b0C 5,000.50 3.14 12:30 1/2 +44 -5 $100'),
    ('currency', '\u00a31,250.00 \u20ac99 $5.00 USD 12 100$ (\u00a35)'),
    ('quotes', '\u201cquoted words\u201d \u2018single\u2019 "straight" \'tick\' \u00abangle\u00bb'),
    ('ellipsis', 'wait... more\u2026then \u2026and ...so on.... end'),
    ('apostrophes', "don't it\u2019s o'clock rock\u2019n\u2019roll '90s dogs'"),
    ('parentheses', 'call(value) (inner words) [square] {curly} f(x)(y) (a)(b) end)'),
    ('marks', 'why?yes! no;but:so,then.And a|b a+b a=b a*b a~b a_b a&b a#b'))


def latin_line_break_cases():
    both = jc('both')
    for name, middle in BREAKS:
        yield name, package(ladder(middle))
        if name in ('slashes', 'hyphen-runs', 'dashes', 'ellipsis', 'quotes'):
            yield f'{name}-justified', package(ladder(middle, both))
    hard = ('internationalization responsibilities communication development understanding documentation characteristics '
            'representative').split()
    make = lambda lead='': ''.join(para(' '.join(hard[(i + j * 3) % 8] + ' ' + words(2, i + j) for j in range(16)),
                                        lead + (both if i % 2 else '')) for i in range(5))
    hyphen = TABSTOP + '<w:autoHyphenation/>'
    yield 'long-words', package(make())
    yield 'hyphenation', package(make(), settings=hyphen)
    yield 'hyphenation-zone-limit', package(
        make(), settings=hyphen + '<w:consecutiveHyphenLimit w:val="1"/><w:hyphenationZone w:val="720"/>')
    yield 'hyphenation-suppressed', package(make('<w:suppressAutoHyphens/>'), settings=hyphen)
    yield 'hyphenation-narrow-columns', package(make(), sect(cols=cols(3, 360)), settings=hyphen)
    yield 'trailing-spaces', package(''.join(
        para(run(words(12, i) + ' ' * n + words(12, i + 3) + ' ' * n), p)
        for i, (n, p) in enumerate((n, p) for n in (3, 12) for p in ('', both, jc('right'), jc('center')))))
    yield 'multiple-spaces', package(''.join(
        para(run(('  ' if i % 2 else '   ').join(words(30, i).split())), p)
        for i, p in enumerate(('', '', both, both, jc('center'), jc('right')))))
    yield 'tabs-at-line-end', package(''.join(
        para(run(words(11, 1) + ' ' + 'l' * (i * 4)) + TAB + run('next ' + words(8, i)), p) for p in ('', both) for i in range(10)))
    yield 'leading-spaces-after-break', package(''.join(
        para(run(words(8, i)) + BR + run(' ' * (i * 2) + words(26, i)), both if i % 2 else '') for i in range(6)))
    yield 'long-unbroken', package(''.join(
        para(run(words(3, i) + ' ' + ('x' * 7 + c) * 14 + ' ' + words(12, i)), both if i % 2 else '')
        for i, c in enumerate('/-._,)')))

    # Follow-ups: where '100$ (' breaks, how far a justified line is compressed
    # for a piece after each mark, and right tabs near the line end.
    def placed(middle, end, width):
        """Text whose `middle`, `width` units of 1/2048 em wide, ends `end` points from the left margin."""
        lead = words(8, 1) + ' '
        rest = (end - width * 12 / 2048 - measured(lead) - measured(' ')) / 12 * 2048
        count = min(range(90), key=lambda n: abs((rest - n * 569) % 512 if rest > n * 569 else 9999))
        dots = round((rest - count * 569) / 512)
        return lead + 'l' * count + '.' * dots + ' ' + middle

    digits = {**ADVANCES, **dict.fromkeys('0123456789$\u20ac\u00a3\u00a5\u2013', 1024), '%': 1706, '-': 682, '(': 682, ')': 682,
              '\u2014': 2048, '/': 569, '.': 512, '#': 1024, 'A': 1479, 'B': 1366}
    wide = lambda content: sum(digits[c] for c in content)
    kept = ('100$', 'abc$', '100\u20ac', '100\u00a3', '100\u00a5', '100%', '100', 'abc', '100#', '$100', '$', '\u20ac')
    for name, after in (('parenthesis', '(value) '), ('word', 'value '), ('number', '250000 ')):
        yield f'currency-before-{name}', package(''.join(para(run(placed(k, 462, wide(k)) + ' ' + after + words(8, i)))
                                                         for i, k in enumerate(kept)))
    pieces = (('space', 'omega omega'), ('hyphen', 'omega-omega'), ('en-dash', 'omega\u2013omega'), ('em-dash', 'omega\u2014omega'),
              ('slash', 'omega/omega'), ('em-dash-spaced', 'omega\u2014 omega'))
    for name, piece in pieces:
        yield f'justified-fit-{name}', package(''.join(
            para(run(placed(piece, 468 + over, wide(piece)) + ' ' + words(12, over)), both) for over in range(-1, 20)))
    for name, where in (('right', ('right', 9360)), ('right-inside', ('right', 9000)), ('center', ('center', 9000)), ('left', ('left', 9000))):
        yield f'tab-near-end-{name}', package(''.join(
            para(run(placed('', 472 - gap, 0)) + TAB + run('tail words'), tabs(where)) for gap in range(0, 84, 6)))

    # Follow-ups: a space after an opening mark or before a closing one, more
    # dashes in a compressed line, the hyphenation zone by mode, and a
    # justified line made of several runs.
    openers = {'(': 682, '[': 682, '{': 983, '\\': 569, '\u201c': 909, '\u2018': 682, '\u00ab': 1024, '<': 1155, '+': 1155, '-': 682, '/': 569, '&': 1593}
    digits.update(openers)
    yield 'space-after-opener', package(''.join(para(run(placed(f'abc{k}', 462, wide(f'abc{k}')) + ' value ' + words(8, i)))
                                                for i, k in enumerate(openers)))
    closers = ')]}!?:;,.%\u201d\u2019\u00bb>\u2026\u00b0\u00a2'
    yield 'space-before-closer', package(''.join(para(run(placed('omega', 466, wide('omega')) + ' ' + k + ' value ' + words(8, i)))
                                                 for i, k in enumerate(closers)))
    pieces = (('double-em-dash', 'five\u2014\u2014six'), ('em-dash-short', 'five\u2014six'), ('space-short', 'five six'),
              ('many-spaces', 'a b c d e f six'), ('many-spaces-dash', 'a b c d e f\u2014six'),
              ('spaced-dashes', 'a \u2013 b \u2014 c\u2014six'))
    for name, piece in pieces:
        yield f'justified-fit-{name}', package(''.join(
            para(run(placed(piece, 468 + over, wide(piece)) + ' ' + words(12, over)), both) for over in range(-1, 20)))
    for mode in (14, 15):
        for zone in (0, 360, 720, 1440):
            settings = hyphen + (f'<w:hyphenationZone w:val="{zone}"/>' if zone else '')
            yield f'hyphenation-mode-{mode}-zone-{zone}', compat(package(make(), settings=settings), mode)
    for name, middle in (('plain', lambda t: run(t)), ('bold', lambda t: run(t, BOLD)), ('superscript', lambda t: run('1', SUPER) + run(t)),
                         ('one-run', None)):
        join = lambda a, t, b: run(a + t + b) if middle is None else run(a) + middle(t) + run(b)
        yield f'justified-runs-{name}', package(''.join(
            para(join(words(5, i) + '.', ' ' + words(3 + i % 3, i + 2), ' ' + words(24, i + 4)), both) for i in range(14)))


# --- compatibility settings

def compat(parts, mode=15, switches=''):
    """The document with one compat block."""
    setting = '<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{}"/>'
    return swap(parts, '<w:compat>' + setting.format(15), '<w:compat>' + switches + setting.format(mode), 'word/settings.xml')


def mixed_document():
    table = tbl(tr(tc('Item', 2340) + tc('Text', 7020), HEADER) + ''.join(
        tr(tc(f'Row {i}', 2340) + tc(text('Cell', 10 + i * 7, i), 7020)) for i in range(4)), (2340, 7020))
    body = para('Mixed document', style('Title'))
    for i in range(3):
        body += para(f'{i + 1} Heading', style('Heading1'))
        body += para(run(sentences(3, i)) + cite(i + 2) + run(' ' + sentences(1, i + 1)), style('BodyText'))
        body += para(run(words(9, i)) + BR + run(words(16, i + 2)), jc('both'))
        body += ''.join(para(sentences(1, i + j), style('Bullet')) for j in range(3))
        body += para(run('Left') + TAB + run('Tabbed') + TAB + run('Right'), tabs(('center', 4000), ('right', 9360, 'dot')))
        if i == 1:
            body += table + auto([text('A', 3), text('B', 20, 2)])
    return package(body + lines(20), sect(references=reference('footer', 'footer1')), styles=BUSINESS, numbering=CLAUSES,
                   stories=stories(footer1=para(run('Page ') + field('PAGE'), jc('center'))),
                   notes={'footnotes': ''.join(note(i + 2, sentences(1, i)) for i in range(3))})


def switch_bodies():
    """(switch, the document that shows its effect)."""
    both = jc('both')
    top = dict(page_break='<w:pageBreakBefore/>', spacing=spacing(before=600))
    yield 'doNotExpandShiftReturn', package(''.join(
        para(run(words(7, i)) + BR + run(words(8, i + 1)) + BR + run(words(22, i + 2)), both) for i in range(4)))
    yield 'ulTrailSpace', package(''.join(
        para(run(words(20, i) + ' ' * 9, '<w:u w:val="single"/>'), p) for i, p in enumerate(('', both, jc('right')))))
    yield 'spaceForUL', package(''.join(para(run(words(30, i), '<w:u w:val="single"/>')) for i in range(5)) + lines(5))
    yield 'noLeading', package(''.join(
        para(run(text(f'Font {i}', 30, i), p)) for i, p in enumerate(('', ARIAL, COURIER, size(36)))) + lines(44))
    yield 'suppressTopSpacing', package(
        tp('First', 5, spacing=spacing(before=600)) + lines(44) + tp('Next', 5, **top)
        + tp('Exact', 20, spacing=spacing(line=600, lineRule='exact')))
    yield 'suppressSpBfAfterPgBrk', package(
        lines(3) + para(PAGE) + tp('After break', 5, spacing=spacing(before=600)) + lines(2) + para(run('Ends') + PAGE)
        + tp('Second', 5, spacing=spacing(before=600)) + tp('Own break', 5, **top))
    yield 'usePrinterMetrics', package(''.join(
        para(run(words(60, i), p), both if i % 2 else '') for i, p in enumerate(('', ARIAL, COURIER, size(19), size(21)))))
    yield 'splitPgBreakAndParaMark', package(
        lines(3) + para(run('Break ends this') + PAGE) + lines(3, 'Next') + para(PAGE) + lines(3, 'Third')
        + para(run('Mid') + PAGE + run('tail')) + para('Last'))
    html = dict(spacing=spacing(beforeAutospacing=1, afterAutospacing=1))
    yield 'doNotUseHTMLParagraphAutoSpacing', package(
        lines(2) + ''.join(tp(f'Auto {i}', 20, i, **html) for i in range(3))
        + tbl(tr(tc(tp('Cell auto', 4, **html) + tp('Cell two', 4, **html), FULL)), (FULL,)) + lines(2, 'After'))
    valued = dict(spacing=spacing(before=200, beforeAutospacing=1, after=100, afterAutospacing=1))
    yield 'doNotUseHTMLParagraphAutoSpacing', 'values', package(lines(2) + ''.join(tp(f'Auto {i}', 20, i, **valued) for i in range(3)) + lines(2))
    yield 'doNotUseHTMLParagraphAutoSpacing', 'plain-spacing', package(
        lines(2) + ''.join(tp(f'Plain {i}', 20, i, spacing=spacing(before=200, after=100 + i * 100)) for i in range(4)) + lines(2))
    ctx = dict(style=style('Tight'))
    inside = tc(tp('Cell one', 5, **ctx) + tp('Cell two', 5, **ctx), 4680)
    beside = tc(tp('Side one', 5, **ctx) + para('Plain') + tp('Side two', 5, **ctx), 4680)
    yield 'allowSpaceOfSameStyleInTable', package(
        tp('Body one', 5, **ctx) + tp('Body two', 5, **ctx) + tbl(tr(inside + beside) * 2, (4680, 4680)) + lines(2),
        styles=pstyle('Tight', ppr=pp(spacing=spacing(before=200, after=200), contextual='<w:contextualSpacing/>')))


def compatibility_cases():
    for mode in (11, 12, 14, 15):
        yield f'mixed-mode-{mode}', compat(mixed_document(), mode)
    for name, *label, parts in switch_bodies():
        for mode in (15, 14):
            stem = '-'.join((name.lower(), *label))
            yield f'{stem}-off-{mode}', compat(parts, mode)
            yield f'{stem}-on-{mode}', compat(parts, mode, f'<w:{name}/>')


# --- business documents

SHADE = '<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>'


def money(value):
    return f'{value:,.2f}'


def ledger(rows, widths, right=(), bold=(), **options):
    """A table with a shaded header row; `bold` row numbers may be negative."""
    def content(r, c, value):
        strong = BOLD if r in bold or r - len(rows) in bold else ''
        return tc(para(run(value, strong), jc('right') if c in right else ''), widths[c], '' if r else SHADE)
    return tbl(''.join(tr(''.join(content(r, c, v) for c, v in enumerate(values)), CANT + ('' if r else HEADER))
                       for r, values in enumerate(rows)), widths, **options)


def office_document_cases():
    s = lambda name, content, **parts: para(content, pp(style=style(name), **parts))
    # No NUMPAGES: the capture reads page 1 while Word is still counting pages.
    page_foot = para(run('Page ') + field('PAGE'), jc('center'))
    foot = reference('footer', 'footer1')
    footed = dict(stories=stories(footer1=page_foot))

    price = lambda i: i * 7.35 + 12
    goods = [(f'{i + 1}', text('Article', 2 + i * 5 % 13, i), str(i % 9 + 1), money(price(i)), money((i % 9 + 1) * price(i)))
             for i in range(38)]
    total = sum((i % 9 + 1) * price(i) for i in range(38))
    sums = [('', label, '', '', money(v)) for label, v in (('Net total', total), ('VAT 20%', total * .2), ('Amount due', total * 1.2))]
    sender = para(run('Northwind Parts Limited', BOLD + size(28))) + para('12 Harbour Street') + para('Bristol BS1 4XX')
    title = (para(run('INVOICE', ARIAL + BOLD + size(36)), jc('right')) + para('Number 2025-0417', jc('right'))
             + para('Date 3 March 2025', jc('right')))
    stop = tabs(('left', 1800))
    head = ''.join(para(run(a) + TAB + run(b), stop) for a, b in (
        ('Customer:', 'Contoso Works Limited'), ('Order:', '4471 of 10 February 2025'), ('Terms:', '30 days net')))
    yield 'invoice', package(
        tbl(tr(tc(sender, 5400) + tc(title, 3960)), (5400, 3960), borders='') + '<w:p/>' + head + '<w:p/>'
        + ledger([('No.', 'Description', 'Qty', 'Price', 'Amount'), *goods, *sums], (700, 4860, 900, 1300, 1600), (2, 3, 4), (0, -1, -3))
        + s('BodyText', sentences(3), spacing=spacing(before=240, after=120))
        + para(run('Bank:', BOLD) + TAB + run('Sort code 00-00-00'), stop), sect(references=foot), styles=BUSINESS, **footed)

    body = s('Title', 'Minutes of the Monthly Meeting')
    facts = dict(tabs=tabs(('left', 1700)), ind=ind(left=1700, hanging=1700), spacing=spacing(after=60))
    body += ''.join(para(run(a, BOLD) + TAB + run(b), pp(**facts)) for a, b in (
        ('Date:', '3 March 2025, 10:00\u201312:30'),
        ('Present:', 'A. Adams (chair), B. Brown, C. Clark, D. Davies, E. Evans, F. Foster, G. Green, H. Hughes and I. Irving'),
        ('Apologies:', 'J. Jones')))
    for i, t in enumerate(('Minutes of the last meeting', 'Matters arising', 'Finance report', 'Building works', 'Staff', 'Safety',
                           'Any other business')):
        body += s('Clause1', t) + ''.join(s('Clause2', sentences(1 + (i + j) % 3, i + j)) for j in range(2 + i % 2))
        body += para(run('Action: ', BOLD) + run(sentences(1, i + 2)) + TAB + run('B. Brown'),
                     pp(tabs=tabs(('right', 9360)), ind=ind(left=720), spacing=spacing(after=120)))
    yield 'minutes', package(body + para('The meeting closed at 12:30.', spacing(before=240)), sect(references=foot),
                             styles=BUSINESS, numbering=CLAUSES, **footed)

    deep = numbering(''.join(lvl(i, 'decimal', '.'.join(f'%{j + 1}' for j in range(i + 1)), linked=f'Deep{i + 1}',
                                 indent=ind(left=720 + i * 144, hanging=720 + i * 144)) for i in range(5)))
    deep_styles = BUSINESS + ''.join(
        pstyle(f'Deep{i + 1}', ppr=pp(num=num(i), spacing=spacing(before=(240, 160, 80, 0, 0)[i], after=80), **(KEEP if i < 2 else {})),
               rpr=(BOLD + size(28), BOLD, '', '', '')[i]) for i in range(5))
    body = s('Title', 'Technical Specification')
    for a in range(4):
        body += s('Deep1', ('General', 'Materials', 'Workmanship', 'Testing')[a])
        for b in range(2):
            body += s('Deep2', text('Part', 3, a + b))
            for level, count, seed in ((3, 2, a + b), (4, 1, a), (4, 2, b + 3), (5, 1, a + 5), (5, 1, a + 6), (3, 1, b + 4)):
                body += s(f'Deep{level}', sentences(count, seed))
    limits = ledger([('Property', 'Unit', 'Minimum', 'Maximum'), ('Density', 'kg/m\u00b3', '2,300', '2,450'),
                     ('Strength', 'N/mm\u00b2', '30', '45'), ('Slump', 'mm', '50', '90')], (3000, 2120, 2120, 1120), (2, 3), (0,),
                    align=jc('center'))
    top = para(run('Specification 417') + TAB + TAB + run('Issue B'), tabs(('center', 4680), ('right', 9360)))
    yield 'specification', package(
        body + para('Table of limits', pp(spacing=spacing(before=200, after=80), jc=jc('center'), **KEEP)) + limits + '<w:p/>',
        sect(references=reference('header', 'header1') + foot), styles=deep_styles, numbering=deep,
        stories=stories(header1=top, footer1=page_foot))

    terms = ''.join(
        s('Clause1', t, spacing=spacing(before=160, after=60)) + ''.join(s('Clause2', sentences(1 + (i + j) % 2, i + j)) for j in range(3))
        for i, t in enumerate(('Interpretation', 'Orders', 'Price', 'Delivery', 'Risk and title', 'Warranty', 'Liability',
                               'Termination', 'Notices', 'Law')))
    yield 'terms-two-columns', normal(package(
        s('Title', 'Terms and Conditions of Sale') + s('BodyText', sentences(2)) + brk(references=foot) + terms * 2,
        sect(kind='continuous', cols=cols(2, 480)), styles=BUSINESS, numbering=CLAUSES, **footed), rpr=size(17))

    def job(i):
        left = para(f'{2010 + i * 3}\u2013{2013 + i * 3}') + para(('Leeds', 'York', 'Bath', 'Hull')[i], jc('right'))
        right = para(run(('Engineer', 'Senior engineer', 'Team leader', 'Manager')[i], BOLD))
        right += para(run('Contoso Works Limited', '<w:i/>'), spacing(after=60))
        return tr(tc(left, 1900) + tc(right + ''.join(s('Bullet', sentences(1, i + j)) for j in range(3 + i % 2)), 7460), CANT)

    rule = '<w:pBdr><w:bottom w:val="single" w:sz="8" w:space="1" w:color="000000"/></w:pBdr>'
    section_head = lambda t: para(run(t, ARIAL + BOLD + size(24)), pp(**KEEP, borders=rule, spacing=spacing(before=280, after=100)))
    skills = auto(['Languages', 'English, French and German'], extra=(
        ('Software', 'Word processing, drawing office systems, project planning and cost control'),
        ('Licences', 'Car, fork-lift truck')), ends=False, borders='')
    schools = ''.join(para(run(a) + TAB + run(b) + TAB + run(c), tabs(('left', 1900), ('right', 9360))) for a, b, c in (
        ('2006\u20132010', 'University of Leeds, BEng', 'First class'), ('1999\u20132006', 'Harbour School', '3 A levels')))
    contact = para('14 Mill Lane, Leeds LS1 2YY \u2022 alex@example.com \u2022 0113 496 0000', pp(spacing=spacing(after=120), jc=jc('center')))
    yield 'resume', package(
        para(run('Alex Example', ARIAL + BOLD + size(44)), jc('center')) + contact + section_head('Profile')
        + s('BodyText', sentences(3, 1)) + section_head('Experience') + tbl(''.join(job(i) for i in range(4)), (1900, 7460), borders='')
        + section_head('Education') + schools + section_head('Skills') + skills + section_head('Referees')
        + para('Available on request.'), styles=BUSINESS, numbering=CLAUSES)

    body = s('Title', 'Agenda') + para('Board meeting, 10:00, Room 4', pp(spacing=spacing(after=300), jc=jc('center')))
    times = tabs(('left', 560), ('right', 7800), ('right', 9360, 'dot'))
    for i in range(16):
        subject = ('Welcome', 'Report of the chair', 'Accounts for the year and the budget', 'Questions')[i % 4]
        body += para(run(f'{i + 1}.') + TAB + run(subject) + TAB + run(('AA', 'BB', 'CC')[i % 3]) + TAB + run(f'{10 + i // 4}:{i % 4 * 15:02d}'),
                     pp(**(KEEP if i % 2 else {}), tabs=times, spacing=spacing(before=160)))
        body += para(sentences(1 + i % 3, i), pp(ind=ind(left=560, right=1800), spacing=spacing(before=40), jc=jc('both')))
        if i % 5 == 2:
            body += ''.join(s('Bullet', sentences(1, i + j), ind=ind(left=1120, hanging=360)) for j in range(3))
    yield 'agenda', package(body, sect(references=foot), styles=BUSINESS, numbering=CLAUSES, **footed)

    widths = (1200, 5160, 1200, 1800)
    sides = [jc('right') if c > 1 else '' for c in range(4)]
    rows = tr(''.join(tc(para(run(v, BOLD), p), x, SHADE) for v, p, x in zip(('Code', 'Description', 'Unit', 'Price'), sides, widths)),
              CANT + HEADER)
    for g, group in enumerate(('Fixings', 'Timber', 'Paint', 'Tools', 'Electrical')):
        rows += tr(tc(para(run(group, BOLD), pp(**KEEP, spacing=spacing(before=80, after=40))), 9360, attrs('gridSpan', val=4) + SHADE), CANT)
        for i in range(17 + g):
            values = (f'{group[0]}{g}{i:02d}', text(group, 1 + i * 3 % 11, i), ('each', 'box', 'm')[i % 3], money(i * 3.45 + g + .5))
            rows += tr(''.join(tc(para(v, p), x) for v, p, x in zip(values, sides, widths)), CANT)
    yield 'price-list', package(
        s('Title', 'Price List') + s('BodyText', sentences(2)) + tbl(rows, widths, margins=cell_margins(20, 100, 20, 100))
        + para(run('Prices exclude VAT.') + ref(2), spacing(before=120)), sect(references=foot), styles=BUSINESS,
        notes=fnotes('Rates valid until 31 December 2025.'), **footed)

    middle = lambda content, before=0, after=0: para(content, pp(spacing=spacing(before=before, after=after), jc=jc('center')))
    body = (s('Title', 'Service Agreement') + middle('between') + middle(run('Northwind Parts Limited', BOLD), 120, 120) + middle('and')
            + middle(run('Contoso Works Limited', BOLD), 120, 480))
    for i, t in enumerate(('Services', 'Term', 'Charges', 'Confidentiality')):
        body += s('Clause1', t) + s('Clause2', run(sentences(2, i)) + (cite(i + 2) if i % 2 else ''))
        body += s('Clause2', sentences(1, i + 3) + ' This includes:') + ''.join(s('Clause3', sentences(1, i + j)) for j in range(3))
    for i, t in enumerate(('Services', 'Charges')):
        body += para(run(f'Schedule {i + 1}', ARIAL + BOLD + size(28)),
                     pp(**KEEP, page_break='<w:pageBreakBefore/>', spacing=spacing(after=60), jc=jc('center')))
        body += para(t, pp(**KEEP, spacing=spacing(after=200), jc=jc('center')))
        body += ledger([('Ref', 'Service', 'Response')] + [(f'{i + 1}.{j + 1}', sentences(1, j), f'{j + 1} h') for j in range(6)],
                       (900, 6660, 1800), (2,), (0,)) + s('BodyText', sentences(2, i), spacing=spacing(before=200, after=120))
    line = tabs(('left', 4320, 'underscore'), ('left', 5040), ('left', 9360, 'underscore'))
    body += ''.join(para(run(x) + TAB + TAB + run(x) + TAB, pp(**KEEP, tabs=line, spacing=spacing(before=400)))
                    for x in ('Signed ', 'Name ', 'Date '))
    yield 'agreement-schedules', package(
        body, sect(references=reference('header', 'header1') + reference('header', 'header2', 'first') + foot
                   + reference('footer', 'footer1', 'first'), title=True), styles=BUSINESS, numbering=CLAUSES,
        notes={'footnotes': ''.join(note(i + 2, sentences(1, i)) for i in (1, 3))},
        stories=stories(header1=para('Service Agreement', jc('right')), header2='<w:p/>', footer1=page_foot))

    # Follow-ups: the first line of the second column after a continuous break.
    for after, before in ((0, 160), (140, 0), (140, 160), (140, 400), (300, 160), (0, 0)):
        yield f'columns-top-after-{after}-before-{before}', package(
            tp('Lead', 14, spacing=spacing(after=after)) + brk(kind='nextPage').replace(
                '<w:p><w:pPr>', '<w:p><w:pPr>' + (spacing(after=after) if after else ''))
            + ''.join(tp(f'Para {i:02d}', 12, i, spacing=spacing(before=before)) for i in range(60)),
            sect(kind='continuous', cols=cols(2, 480)))
