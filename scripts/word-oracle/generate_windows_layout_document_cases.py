"""Build the parts of the wave-5 Windows Word layout probes of round 116.

Tables across pages, nested and styled tables, floating tables, sections,
style inheritance, business documents and Japanese text. Each generator
yields (case name, parts); generate_windows_layout_probe_cases registers them
as cohorts and writes the documents.
"""
from generate_windows_layout_feature_cases import field, lines, package, para, reference, run, words

TAB = '<w:r><w:tab/></w:r>'
PAGE = '<w:r><w:br w:type="page"/></w:r>'
ARIAL = '<w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>'
COURIER = '<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
TABSTOP = '<w:defaultTabStop w:val="720"/>'
FULL = 9360


# --- elements

def attrs(tag, **values):
    return f'<w:{tag} ' + ' '.join(f'w:{key}="{value}"' for key, value in values.items()) + '/>'


def spacing(**values):
    return attrs('spacing', **values)


def ind(**values):
    return attrs('ind', **values)


def jc(value):
    return attrs('jc', val=value)


def style(name):
    return attrs('pStyle', val=name)


def size(half_points):
    return attrs('sz', val=half_points)


PPR = ('style', 'keep_next', 'keep_lines', 'page_break', 'widow', 'num', 'borders', 'shading', 'tabs', 'kinsoku',
       'word_wrap', 'overflow', 'top_line', 'auto_de', 'auto_dn', 'snap', 'spacing', 'ind', 'contextual', 'jc',
       'align', 'outline')


def pp(**parts):
    """Paragraph properties in schema order."""
    assert set(parts) <= set(PPR), parts
    return ''.join(parts.get(key, '') for key in PPR)


KEEP = {'keep_next': '<w:keepNext/>'}


def tabs(*stops):
    return '<w:tabs>' + ''.join(
        f'<w:tab w:val="{kind}"' + ''.join(f' w:leader="{leader}"' for leader in leaders) + f' w:pos="{position}"/>'
        for kind, position, *leaders in stops) + '</w:tabs>'


def text(label, count=0, seed=0):
    return f'{label} {words(count, seed)}' if count else label


def tp(label, count=0, seed=0, **parts):
    return para(text(label, count, seed), pp(**parts))


def page_margins(**changes):
    values = dict(top=1440, right=1440, bottom=1440, left=1440, header=720, footer=720, gutter=0)
    values.update(changes)
    return attrs('pgMar', **values)


LETTER = '<w:pgSz w:w="12240" w:h="15840"/>'
LANDSCAPE = '<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>'


def sect(*, references='', notes='', kind='', size=LETTER, margins=None, borders='', numbers='', cols='', valign='',
         title='', grid=''):
    """Section properties in schema order."""
    kind = attrs('type', val=kind) if kind else ''
    valign = attrs('vAlign', val=valign) if valign else ''
    return (f'<w:sectPr>{references}{notes}{kind}{size}{margins or page_margins()}{borders}{numbers}{cols}{valign}'
            f'{"<w:titlePg/>" if title else ""}{grid}</w:sectPr>')


def brk(**options):
    return f'<w:p><w:pPr>{sect(**options)}</w:pPr></w:p>'


def cols(count, space=720, sep=False):
    return f'<w:cols w:num="{count}"{" w:sep=" + chr(34) + "1" + chr(34) if sep else ""} w:space="{space}"/>'


def edge(side, size=4, space=0, kind='single'):
    return f'<w:{side} w:val="{kind}" w:sz="{size}" w:space="{space}" w:color="000000"/>'


ALL = ('top', 'left', 'bottom', 'right', 'insideH', 'insideV')


def table_borders(size=4, sides=ALL):
    return '<w:tblBorders>' + ''.join(edge(side, size) for side in sides) + '</w:tblBorders>'


def tbl(rows, grid, *, name='', float_='', width=None, align='', cell_spacing='', indent='', borders=None, layout='fixed',
        margins='', look=''):
    width = width or '<w:tblW w:w="0" w:type="auto"/>'
    borders = table_borders() if borders is None else borders
    name = f'<w:tblStyle w:val="{name}"/>' if name else ''
    layout = f'<w:tblLayout w:type="{layout}"/>' if layout else ''
    columns = ''.join(f'<w:gridCol w:w="{column}"/>' for column in grid)
    return (f'<w:tbl><w:tblPr>{name}{float_}{width}{align}{cell_spacing}{indent}{borders}{layout}{margins}{look}</w:tblPr>'
            f'<w:tblGrid>{columns}</w:tblGrid>{rows}</w:tbl>')


def tc(content, width, properties='', kind='dxa'):
    if not content.startswith('<'):
        content = para(content)
    return f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="{kind}"/>{properties}</w:tcPr>{content}</w:tc>'


def tr(cells, properties=''):
    properties = f'<w:trPr>{properties}</w:trPr>' if properties else ''
    return f'<w:tr>{properties}{cells}</w:tr>'


def height(value, rule='atLeast'):
    return attrs('trHeight', val=value, hRule=rule)


def cell_margins(top, left, bottom, right):
    return '<w:tblCellMar>' + ''.join(f'<w:{side} w:w="{value}" w:type="dxa"/>' for side, value in (
        ('top', top), ('left', left), ('bottom', bottom), ('right', right))) + '</w:tblCellMar>'


def valign(value):
    return attrs('vAlign', val=value)


CANT = '<w:cantSplit/>'
HEADER = '<w:tblHeader/>'
VSTART, VNEXT = '<w:vMerge w:val="restart"/>', '<w:vMerge/>'


# --- tables across pages

TWO_COLUMNS = (2340, 7020)


def row(index, count=6, properties='', tag='Row', **paragraph):
    """A row with its number on the left and `count` words on the right."""
    return tr(tc(tp(f'{tag} {index:02d}', **paragraph), 2340)
              + tc(tp(f'{tag[0]}{index}', count, index, **paragraph), 7020), properties)


def grid_rows(order, **options):
    return tbl(''.join(order), TWO_COLUMNS, **options)


def page_table_cases():
    after = lines(3, 'After table')
    order = [row(i, (20, 75, 40, 110)[i % 4], CANT if i % 2 else '') for i in range(1, 16)]
    yield 'cant-split-alternating', package(lines(5) + grid_rows(order) + after)
    thirds = (3120, 3120, 3120)
    uneven = ''.join(tr(''.join(tc(text(f'R{r}C{c}', (12, 90, 260)[(r + c) % 3], r * 3 + c), 3120) for c in range(3)))
                     for r in range(4))
    yield 'split-uneven-cells', package(lines(20) + tbl(uneven, thirds) + after)
    many = ''.join(tp(f'Cell paragraph {i}', (10, 30, 20)[i % 3], i, spacing=spacing(before=120, after=180)) for i in range(16))
    other = ''.join(tp(f'Other {i}', 8, i) for i in range(24))
    yield 'split-cell-paragraph-spacing', package(
        lines(30) + tbl(tr(tc(many, 5200) + tc(other, 4160)) + tr(tc('Last left', 5200) + tc('Last right', 4160)),
                        (5200, 4160)) + after)
    heads = (row(1, 3, HEADER + height(700), 'Head') + row(2, 3, HEADER + height(500, 'exact'), 'Head')
             + row(3, 16, HEADER, 'Head'))
    yield 'three-header-rows-heights', package(
        lines(25) + grid_rows([heads] + [row(i, 8) for i in range(1, 75)]) + after)
    yield 'header-row-long-split-row', package(
        lines(30) + grid_rows([row(1, 14, HEADER, 'Head'), row(1, 20), row(2, 700), row(3, 20)]) + after)
    yield 'header-row-at-page-bottom', package(
        lines(44) + grid_rows([row(1, 3, HEADER + height(500), 'Head')] + [row(i, 14) for i in range(1, 8)]) + after)
    chain = [row(i, 14, **(KEEP if 4 <= i <= 8 else {})) for i in range(1, 14)]
    yield 'keep-next-inside-rows', package(lines(34) + grid_rows(chain) + after)
    first_only = [tr(tc(tp(f'Kept {i}', **(KEEP if 4 <= i <= 8 else {})), 2340) + tc(text(f'K{i}', 14, i), 7020))
                  for i in range(1, 14)]
    yield 'keep-next-first-cell-only', package(lines(34) + grid_rows(first_only) + after)

    def merged(count, label_words, align='', breaks=()):
        rows = ''
        for i in range(count):
            first = i % 12 == 0
            left = text(f'Merged {i // 12}', label_words, i) if first else '<w:p/>'
            rows += tr(tc(left, 2340, (VSTART if first else VNEXT) + (valign(align) if align else ''))
                       + tc(text(f'M{i}', 10 + i % 3 * 8, i), 7020))
        return tbl(rows, TWO_COLUMNS)

    yield 'vmerge-over-break', package(lines(34) + merged(30, 12) + after)
    yield 'vmerge-long-text-over-break', package(lines(38) + merged(24, 60) + after)
    yield 'vmerge-center-over-break', package(lines(34) + merged(30, 4, 'center') + after)
    small = [row(i, 8) for i in range(1, 5)]
    yield 'after-page-break', package(
        lines(3) + para(PAGE) + grid_rows(small) + lines(3, 'Between') + para(run('Break ends this') + PAGE)
        + grid_rows(small) + after)
    for fill in (41, 42, 43):
        yield f'page-bottom-fill-{fill}', package(lines(fill) + grid_rows(small) + after)
    for value in (0, 1):
        widow = {'widow': attrs('widowControl', val=value)}
        order = [tr(tc(tp(f'Widow {i}', **widow), 2340) + tc(tp(f'W{i}', 62, i, **widow), 7020)) for i in range(1, 12)]
        yield f'widow-{value}-cells', package(lines(37) + grid_rows(order) + after)
    least = [row(i, 5 + 30 * (i % 2), height(3000)) for i in range(1, 9)]
    yield 'at-least-rows-tall', package(lines(8) + grid_rows(least) + after)
    broken = [row(1), row(2), row(3, page_break='<w:pageBreakBefore/>'), row(4), row(5)]
    yield 'page-break-before-in-row', package(lines(3) + grid_rows(broken) + after)

    # Follow-ups: a merged group that stays on one page, a label that needs no
    # more than its own row, and one row kept with the next.
    yield 'vmerge-inside-page', package(lines(3) + merged(12, 60) + after)
    yield 'vmerge-short-label-over-break', package(lines(34) + merged(30, 0) + after)
    pair = [row(i, 14, **(KEEP if i == 6 else {})) for i in range(1, 14)]
    yield 'keep-next-one-row', package(lines(33) + grid_rows(pair) + after)
    yield 'keep-next-one-row-cant-split', package(
        lines(33) + grid_rows([row(i, 14, CANT, **(KEEP if i == 6 else {})) for i in range(1, 14)]) + after)


# --- nested and styled tables

def inner(rows=2, widths=(1500, 1500), tag='In', **options):
    return tbl(''.join(tr(''.join(tc(text(f'{tag}{r}{c}', 2 + (r + c) % 2 * 4, r + c), width)
                                  for c, width in enumerate(widths))) for r in range(rows)), widths, **options)


def outer(content, side='Side cell', widths=(5400, 3960), **options):
    rows = (tr(tc(text('Outer top left', 6), widths[0]) + tc(text('Outer top right', 12, 2), widths[1]))
            + tr(tc(content, widths[0]) + tc(text(side, 14, 4), widths[1]))
            + tr(tc(text('Outer last left', 10, 6), widths[0]) + tc('Outer last right', widths[1])))
    return para(text('Before the outer table', 10)) + tbl(rows, widths, **options) + para(text('After the outer table', 24, 5))


def table_style(*, base='', ppr='', rpr='', conditions=(), name='Probe', margins=''):
    parts = ''.join(
        f'<w:tblStylePr w:type="{kind}">' + (f'<w:pPr>{p}</w:pPr>' if p else '') + (f'<w:rPr>{r}</w:rPr>' if r else '')
        + (f'<w:tblPr/><w:tcPr>{c}</w:tcPr>' if c else '') + '</w:tblStylePr>' for kind, p, r, c in conditions)
    base = f'<w:basedOn w:val="{base}"/>' if base else ''
    return (f'<w:style w:type="table" w:styleId="{name}"><w:name w:val="{name} Table"/>{base}'
            + (f'<w:pPr>{ppr}</w:pPr>' if ppr else '') + (f'<w:rPr>{rpr}</w:rPr>' if rpr else '')
            + f'<w:tblPr><w:tblStyleRowBandSize w:val="1"/><w:tblStyleColBandSize w:val="1"/>{table_borders()}{margins}</w:tblPr>'
            + parts + '</w:style>')


def look(**flags):
    values = dict(firstRow=0, lastRow=0, firstColumn=0, lastColumn=0, noHBand=1, noVBand=1)
    values.update(flags)
    return attrs('tblLook', val='0000', **values)


def styled_rows(rows=6, widths=(2340,) * 4, kind='dxa'):
    return ''.join(tr(''.join(tc(text(f'S{r}{c}', (1, 6, 2, 4)[(r + c) % 4], r + c), width if kind == 'dxa' else 0, kind=kind)
                              for c, width in enumerate(widths))) for r in range(rows))


def nested_table_cases():
    yield 'basic', package(outer(inner() + para('After inner')))
    yield 'ends-with-empty-paragraph', package(outer(inner() + '<w:p/>'))
    yield 'between-paragraphs-spaced', package(outer(
        tp('Before inner', spacing=spacing(after=240)) + inner() + tp('After inner', spacing=spacing(before=240, after=120))))
    yield 'two-inner', package(outer(inner() + para('Between inner') + inner(3, (1000, 2500), 'Jn') + '<w:p/>'))
    yield 'outer-margins-inherited', package(outer(inner() + para('After inner'), margins=cell_margins(100, 300, 200, 250)))
    yield 'inner-margins', package(outer(inner(margins=cell_margins(150, 400, 100, 50)) + para('After inner')))
    for align in ('center', 'right'):
        yield f'inner-jc-{align}', package(outer(inner(align=jc(align)) + para('After inner')))
    yield 'inner-indents', package(outer(
        inner(indent='<w:tblInd w:w="-300" w:type="dxa"/>') + para('After negative')
        + inner(tag='Jn', indent='<w:tblInd w:w="500" w:type="dxa"/>') + para('After positive')))
    half = '<w:tblW w:w="{}" w:type="pct"/>'
    yield 'inner-percent-width', package(outer(
        inner(width=half.format(5000), layout='') + para('After full') + inner(tag='Jn', width=half.format(2500), layout='')
        + para('After half')))
    autos = tbl(''.join(tr(''.join(tc(value, 0, kind='auto') for value in pair)) for pair in (
        ('Short', 'A longer automatic cell'), ('Automatic first', 'Tail'))), (1500, 1500), layout='')
    yield 'inner-autofit', package(outer(autos + para('After inner')))
    deep = inner(1, (900, 900), 'Deep') + para('After deep')
    middle = tbl(tr(tc(deep, 2600) + tc('Middle side', 1800)) + tr(tc('Middle last', 2600) + tc('Middle end', 1800)),
                 (2600, 1800))
    yield 'three-levels', package(outer(middle + para('After middle')))
    yield 'inner-over-page-break', package(lines(30) + outer(
        para('Lead inner') + inner(20, (2200, 2200)) + para('After inner')))
    yield 'inner-thick-borders', package(outer(inner(borders=table_borders(36)) + para('After inner')))

    widths = (2340,) * 4
    bold, large = '<w:b/>', ARIAL + '<w:b/>' + size(32)
    around = lambda table: para(text('Before the styled table', 10)) + table + para(text('After the styled table', 20, 5))
    first = table_style(conditions=(('firstRow', '', large, ''),))
    yield 'style-first-row-large', package(around(tbl(styled_rows(), widths, name='Probe', borders='', look=look(firstRow=1))),
                                           styles=first)
    bands = table_style(conditions=(('band1Horz', spacing(before=120, after=60), bold, ''), ('band2Horz', jc('right'), '<w:i/>', '')))
    yield 'style-row-bands', package(around(tbl(styled_rows(), widths, name='Probe', borders='', look=look(firstRow=1, noHBand=0))),
                                     styles=bands)
    edges = table_style(conditions=(('firstCol', '', bold, ''), ('lastCol', jc('right'), bold, ''), ('lastRow', '', large, ''),
                                    ('neCell', '', '<w:i/>', '')))
    flags = look(firstRow=1, lastRow=1, firstColumn=1, lastColumn=1)
    yield 'style-edges', package(around(tbl(styled_rows(), widths, name='Probe', borders='', look=flags)), styles=edges)
    yield 'style-edges-autofit', package(around(tbl(styled_rows(widths=(0,) * 4, kind='auto'), widths, name='Probe', borders='',
                                                    layout='', look=flags)), styles=edges)
    thick = '<w:tcBorders>' + edge('top', 24) + edge('bottom', 36) + '</w:tcBorders>'
    ruled = table_style(conditions=(('firstRow', '', '', thick),))
    yield 'style-first-row-borders', package(around(tbl(styled_rows(), widths, name='Probe', borders='', look=look(firstRow=1))),
                                             styles=ruled)
    yield 'style-margins', package(around(tbl(styled_rows(), widths, name='Probe', borders='', look=look())),
                                   styles=table_style(margins=cell_margins(80, 260, 140, 60)))

    def bordered(make):
        return tbl(''.join(tr(''.join(tc(text(f'B{r}{c}', 5, r * 3 + c), 3120, make(r, c)) for c in range(3)))
                           for r in range(4)), (3120,) * 3)

    def cell_edges(**sizes):
        return '<w:tcBorders>' + ''.join(edge(side, sizes[side]) for side in ('top', 'left', 'bottom', 'right')
                                         if side in sizes) + '</w:tcBorders>'

    yield 'cell-border-left-widths', package(around(bordered(lambda r, c: cell_edges(left=(4, 12, 24, 48)[r]))))
    yield 'cell-border-top-widths', package(around(bordered(lambda r, c: cell_edges(top=(4, 12, 24, 48)[r]) if c == 1 else '')))
    yield 'cell-border-bottom-widths', package(around(bordered(lambda r, c: cell_edges(bottom=(48, 24, 12, 4)[r]) if c == 0 else '')))

    # Follow-ups: the text origin for each border width, nested and not, and
    # which row starts the bands.
    thickness = (2, 4, 6, 8, 12, 18, 24, 36, 48)
    tables = ''.join(inner(1, tag=f'Z{value}', borders=table_borders(value)) + para(f'After {value}') for value in thickness)
    yield 'border-sizes-inner', package(outer(tables))
    yield 'border-sizes-body', package(para('Before') + tables)
    yield 'border-sizes-inner-right', package(outer(''.join(
        inner(1, tag=f'Z{value}', borders=table_borders(value), align=jc('right')) + para(f'After {value}') for value in thickness)))
    for name, start, extra in (('first-row-defined', 1, (('firstRow', '', large, ''),)), ('first-row-off', 0, ()),
                               ('first-row-off-defined', 0, (('firstRow', '', large, ''),))):
        banded = table_style(conditions=extra + (('band1Horz', spacing(before=120), '<w:b/>', ''), ('band2Horz', jc('right'), '', '')))
        yield f'style-bands-{name}', package(around(tbl(styled_rows(), widths, name='Probe', borders='',
                                                        look=look(firstRow=start, noHBand=0))), styles=banded)
    yield 'style-whole-table-large', package(around(tbl(styled_rows(), widths, name='Probe', borders='', look=look())),
                                             styles=table_style(rpr=large))


# --- floating tables

def floating(**values):
    return attrs('tblpPr', **values)


NEAR = dict(leftFromText=180, rightFromText=180)


def small(tag='Float', rows=4, widths=(1400, 1400), **options):
    return tbl(''.join(tr(''.join(tc(f'{tag} {r}{c}', width) for c, width in enumerate(widths))) for r in range(rows)),
               widths, **options)


def flowed(table, before=20, count=3):
    return (para(text('Lead paragraph', before)) + table
            + ''.join(para(text(f'Around {index}', 90, index * 3)) for index in range(count)))


def floating_table_cases():
    for name, where in (
        ('text-left', dict(vertAnchor='text', horzAnchor='margin', tblpY=1)),
        ('text-x-offset', dict(vertAnchor='text', horzAnchor='margin', tblpX=3000, tblpY=1)),
        ('text-right', dict(vertAnchor='text', horzAnchor='margin', tblpXSpec='right', tblpY=1)),
        ('text-center', dict(vertAnchor='text', horzAnchor='margin', tblpXSpec='center', tblpY=300)),
        ('column-anchor', dict(vertAnchor='text', horzAnchor='text', tblpX=720, tblpY=200)),
        ('page-page', dict(vertAnchor='page', horzAnchor='page', tblpX=2880, tblpY=3600)),
        ('margin-margin', dict(vertAnchor='margin', horzAnchor='margin', tblpX=5000, tblpY=1500)),
        ('margin-bottom-right', dict(vertAnchor='margin', horzAnchor='margin', tblpXSpec='right', tblpYSpec='bottom')),
        ('page-center-center', dict(vertAnchor='page', horzAnchor='page', tblpXSpec='center', tblpYSpec='center')),
    ):
        yield name, package(flowed(small(float_=floating(**NEAR, **where)), count=8))
    wide = dict(leftFromText=700, rightFromText=700, topFromText=300, bottomFromText=500)
    yield 'distances-large', package(flowed(small(float_=floating(
        **wide, vertAnchor='text', horzAnchor='margin', tblpX=2800, tblpY=600)), count=4))
    yield 'distances-zero', package(flowed(small(float_=floating(
        leftFromText=0, rightFromText=0, vertAnchor='text', horzAnchor='margin', tblpY=1)), count=4))
    yield 'narrow-side', package(flowed(small(widths=(3900, 3900), float_=floating(
        **NEAR, vertAnchor='text', horzAnchor='margin', tblpY=1)), count=3))
    yield 'full-width', package(flowed(small(widths=(4680, 4680), float_=floating(
        **NEAR, vertAnchor='text', horzAnchor='margin', tblpY=1)), count=3))
    left = floating(**NEAR, vertAnchor='text', horzAnchor='margin', tblpY=1)
    right = floating(**NEAR, vertAnchor='text', horzAnchor='margin', tblpXSpec='right', tblpY=1)
    yield 'two-left-right', package(flowed(small('First', float_=left) + '<w:p/>' + small('Second', 6, float_=right), count=4))
    yield 'two-left-left', package(flowed(small('First', float_=left) + para(text('Between', 12)) + small('Second', float_=left),
                                          count=4))
    yield 'anchor-heading-spacing', package(
        para(text('Lead paragraph', 20)) + small(float_=left) + tp('Spaced anchor', 30, 2, spacing=spacing(before=360, after=240))
        + ''.join(para(text(f'Around {i}', 70, i)) for i in range(3)))
    yield 'near-page-bottom', package(lines(42) + small(rows=8, float_=left) + ''.join(
        para(text(f'Around {i}', 90, i)) for i in range(3)))
    yield 'long-table-splits', package(lines(20) + small(rows=45, float_=left) + ''.join(
        para(text(f'Around {i}', 90, i)) for i in range(8)))
    yield 'in-two-columns', package(flowed(small(widths=(1000, 1000), float_=left), count=7), sect(cols=cols(2)))

    # Follow-ups: the narrowest gap that takes text on either side, and the
    # width a line may fill beside the table.
    letters = ' '.join('abcdefghijklmnopqrstuvwxyz' * 5)
    steps = (200, 300, 400, 500, 600, 700, 800, 1000, 1200, 1500)
    for side in ('left', 'right'):
        body = ''
        for gap in steps:
            where = dict(tblpX=gap) if side == 'left' else dict(tblpX=FULL - 2800 - gap)
            body += (para(f'Gap {gap}') + small(f'G{gap}', 2, float_=floating(**NEAR, vertAnchor='text', horzAnchor='text', tblpY=1, **where))
                     + para(letters))
        yield f'{side}-gap-steps', package(body)
    # The table moves 0.1 pt a step across the place where one more word fits.
    words_left = 'beta kappa omega sigma'
    for anchor in ('margin', 'text'):
        body = ''
        for step in range(14):
            place = round(measured(words_left) * 20) + 180 - 4 + 2 * step
            body += (para(f'Step {step}') + small(f'P{step}', 1, float_=floating(**NEAR, vertAnchor='text', horzAnchor=anchor, tblpX=place, tblpY=1))
                     + para(' '.join([words_left] * 4)))
        yield f'left-fit-steps-{anchor}', package(body)
    yield 'margin-bottom-left', package(flowed(small(float_=floating(
        **NEAR, vertAnchor='margin', horzAnchor='margin', tblpY=12000)), count=8))


# Advance widths in units of 2048 per em, as Times New Roman states them.
ADVANCES = dict(zip(' abcdefghijklmnopqrstuvwxyz', (512, 909, 1024, 909, 1024, 909, 682, 1024, 1024, 569, 569, 1024, 569, 1593,
                                                    1024, 1024, 1024, 1024, 682, 797, 569, 1024, 1024, 1479, 1024, 1024, 909)))


def measured(content, points=12):
    """The width of lower case Times New Roman text in points."""
    return sum(ADVANCES[character] for character in content) * points / 2048


# --- sections

def stories(**texts):
    result = {}
    for index, (key, content) in enumerate(texts.items()):
        result[key] = ('header' if key.startswith('header') else 'footer', content)
    return result


def prose(label, count, length=40, seed=0, **parts):
    return ''.join(tp(f'{label} {i}', length, seed + i * 3, **parts) for i in range(count))


HEADING = dict(KEEP, spacing=spacing(before=240, after=120))


def headed(label, count, length=45):
    return ''.join(para(run(f'{label} heading {i}', ARIAL + '<w:b/>' + size(28)), pp(**HEADING))
                   + tp(f'{label} text {i}', length, i * 5, spacing=spacing(after=120)) for i in range(count))


def section_cases():
    wide, narrow = page_margins(left=2880, right=720), page_margins(left=720, right=2880)
    yield 'continuous-three-margins', package(
        prose('First', 4) + brk(margins=wide) + prose('Second', 4) + brk(kind='continuous', margins=narrow)
        + prose('Third', 8), sect(kind='continuous'))
    yield 'balance-headings', package(
        prose('Lead', 2) + brk() + headed('Column', 5) + brk(kind='continuous', cols=cols(2)) + prose('Tail', 2),
        sect(kind='continuous'))
    yield 'balance-spacing', package(
        prose('Lead', 2) + brk() + prose('Column', 7, 25, spacing=spacing(before=200, after=300))
        + brk(kind='continuous', cols=cols(3, 360)) + prose('Tail', 2), sect(kind='continuous'))
    yield 'balance-keep-lines', package(
        prose('Lead', 2) + brk() + prose('Column', 5, 40, keep_lines='<w:keepLines/>')
        + brk(kind='continuous', cols=cols(2)) + prose('Tail', 2), sect(kind='continuous'))
    table = tbl(''.join(tr(tc(f'Cell {r} left', 2000) + tc(text(f'Cell {r}', 5, r), 2000)) for r in range(8)), (2000, 2000))
    yield 'balance-table', package(
        prose('Lead', 2) + brk() + prose('Column', 2, 30) + table + prose('Column after', 2, 30)
        + brk(kind='continuous', cols=cols(2)) + prose('Tail', 2), sect(kind='continuous'))
    yield 'columns-two-three-one', package(
        prose('Two', 12, 45) + brk(cols=cols(2)) + prose('Three', 14, 45) + brk(kind='continuous', cols=cols(3, 400, True))
        + prose('One', 4), sect(kind='continuous'))
    refs = reference('header', 'header1') + reference('header', 'header2', 'even') + reference('footer', 'footer1')
    parts = stories(header1=para(run('Odd header ') + field('PAGE'), pp(jc=jc('right'))),
                    header2=para(run('Even header ') + field('PAGE')),
                    footer1=para(run('Footer page ') + field('PAGE') + run(' of section ') + field('SECTION')))
    for kind in ('evenPage', 'oddPage'):
        yield f'{kind.lower()}-headers', package(
            prose('First', 3) + brk(references=refs) + prose('Second', 3) + brk(kind=kind) + prose('Third', 3),
            sect(kind=kind, numbers='<w:pgNumType w:start="7"/>'), stories=parts,
            settings=TABSTOP + '<w:evenAndOddHeaders/>')
    spaced = dict(spacing=spacing(before=120, after=240))
    for align in ('center', 'bottom', 'both'):
        yield f'valign-{align}-sections', package(
            prose('Aligned', 4, 30, **spaced) + brk(valign=align) + prose('Top', 3, 30) + brk(kind='nextPage')
            + headed('Aligned again', 3) + table + '<w:p/>', sect(kind='nextPage', valign=align))
    borders = lambda offset, space, size=12: (f'<w:pgBorders w:offsetFrom="{offset}">' + ''.join(
        edge(side, size, space) for side in ('top', 'left', 'bottom', 'right')) + '</w:pgBorders>')
    refs = reference('header', 'header1') + reference('footer', 'footer1')
    parts = stories(header1=lines(4, 'Header'), footer1=lines(4, 'Footer'))
    for offset in ('text', 'page'):
        yield f'page-borders-{offset}', package(prose('Bordered', 18), sect(references=refs, borders=borders(offset, 24)),
                                                stories=parts)
    mirror = '<w:mirrorMargins/>' + TABSTOP
    facing = page_margins(left=2160, right=1080, gutter=500)
    yield 'mirror-gutter-sections', package(
        prose('First', 14) + brk(margins=facing) + prose('Second', 14)
        + brk(kind='nextPage', margins=page_margins(left=1080, right=2160, gutter=300)) + prose('Third', 3),
        sect(kind='oddPage', margins=facing), settings=mirror)
    yield 'gutter-columns', package(prose('Gutter', 24), sect(margins=page_margins(gutter=900), cols=cols(2)))
    yield 'landscape-middle', package(
        prose('Portrait', 4) + brk() + prose('Landscape', 6) + table + '<w:p/>' + brk(kind='nextPage', size=LANDSCAPE)
        + prose('Portrait again', 4), sect(kind='nextPage'))

    # Follow-ups.
    plain = stories(footer1=para(run('Page ') + field('PAGE')))
    foot = reference('footer', 'footer1')
    for kind, start in (('evenPage', 7), ('evenPage', 8), ('oddPage', 8), ('nextPage', 7)):
        yield f'{kind.lower()}-start-{start}', package(
            prose('First', 2) + brk(references=foot) + prose('Second', 2), sect(kind=kind, numbers=f'<w:pgNumType w:start="{start}"/>'),
            stories=plain)
    for align in ('bottom', 'both'):
        one = sect(valign=align)
        yield f'valign-{align}-final-empty', package(prose('Text', 4, 30) + '<w:p/>', one)
        yield f'valign-{align}-table-final-empty', package(prose('Text', 2, 30) + table + '<w:p/>', one)
        yield f'valign-{align}-table-final-text', package(prose('Text', 2, 30) + table + para('Final text'), one)
        yield f'valign-{align}-space-after', package(prose('Text', 4, 30, spacing=spacing(after=400)), one)
        yield f'valign-{align}-space-before', package(prose('Text', 4, 30, spacing=spacing(before=400)), one)
    balanced = lambda content, count=2: package(prose('Lead', 1) + brk() + content + brk(kind='continuous', cols=cols(count))
                                                + prose('Tail', 1), sect(kind='continuous'))
    yield 'balance-space-after', balanced(prose('Column', 7, 25, spacing=spacing(after=300)), 3)
    yield 'balance-space-before', balanced(prose('Column', 7, 25, spacing=spacing(before=300)), 3)
    yield 'balance-no-space', balanced(prose('Column', 7, 25), 3)
    yield 'balance-table-only', balanced(table)
    yield 'balance-keep-next', balanced(''.join(tp(f'Column {i}', 12, i, **(KEEP if i in (3, 4, 5) else {})) for i in range(9)))


# --- styles

def pstyle(name, *, base='Normal', ppr='', rpr='', link='', title=None, default=False):
    base = f'<w:basedOn w:val="{base}"/>' if base else ''
    link = f'<w:link w:val="{link}"/>' if link else ''
    return (f'<w:style w:type="paragraph" w:styleId="{name}"><w:name w:val="{title or name}"/>{base}{link}'
            + (f'<w:pPr>{ppr}</w:pPr>' if ppr else '') + (f'<w:rPr>{rpr}</w:rPr>' if rpr else '') + '</w:style>')


def cstyle(name, rpr, *, base='', link='', title=None):
    base = f'<w:basedOn w:val="{base}"/>' if base else ''
    link = f'<w:link w:val="{link}"/>' if link else ''
    return (f'<w:style w:type="character" w:styleId="{name}"><w:name w:val="{title or name}"/>{base}{link}'
            f'<w:rPr>{rpr}</w:rPr></w:style>')


def cs(name, extra=''):
    return f'<w:rStyle w:val="{name}"/>{extra}'


def swap(parts, old, new, part='word/styles.xml'):
    parts = dict(parts)
    assert old in parts[part], old
    parts[part] = parts[part].replace(old, new)
    return parts


NORMAL = '<w:name w:val="Normal"/>'


def normal(parts, ppr='', rpr=''):
    return swap(parts, NORMAL, NORMAL + (f'<w:pPr>{ppr}</w:pPr>' if ppr else '') + (f'<w:rPr>{rpr}</w:rPr>' if rpr else ''))


def defaults(parts, sz=None, spaces=None):
    if sz:
        parts = swap(parts, '<w:sz w:val="24"/><w:szCs w:val="24"/>', f'<w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/>')
    if spaces:
        parts = swap(parts, '<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>', spaces)
    return parts


def lvl(index, fmt, label, *, start=1, suff=None, align='left', indent=None, linked='', properties=''):
    indent = ind(left=720 * (index + 1), hanging=360) if indent is None else indent
    linked = f'<w:pStyle w:val="{linked}"/>' if linked else ''
    suff = f'<w:suff w:val="{suff}"/>' if suff else ''
    properties = f'<w:rPr>{properties}</w:rPr>' if properties else ''
    return (f'<w:lvl w:ilvl="{index}"><w:start w:val="{start}"/><w:numFmt w:val="{fmt}"/>{linked}{suff}'
            f'<w:lvlText w:val="{label}"/><w:lvlJc w:val="{align}"/>' + (f'<w:pPr>{indent}</w:pPr>' if indent else '')
            + f'{properties}</w:lvl>')


def numbering(*abstracts):
    return (''.join(f'<w:abstractNum w:abstractNumId="{i}"><w:multiLevelType w:val="multilevel"/>{levels}</w:abstractNum>'
                    for i, levels in enumerate(abstracts))
            + ''.join(f'<w:num w:numId="{i + 1}"><w:abstractNumId w:val="{i}"/></w:num>' for i in range(len(abstracts))))


def num(level=None, number=1):
    level = f'<w:ilvl w:val="{level}"/>' if level is not None else ''
    return f'<w:numPr>{level}<w:numId w:val="{number}"/></w:numPr>'


HEADINGS = ''.join(pstyle(f'Heading{i}', title=f'heading {i}', ppr=pp(
    **KEEP, keep_lines='<w:keepLines/>', spacing=spacing(before=before, after=after), outline=attrs('outlineLvl', val=i - 1)),
    rpr=ARIAL + '<w:b/>' + size(sz)) for i, before, after, sz in ((1, 480, 120, 32), (2, 300, 80, 26), (3, 200, 40, 22)))


def package_with(body, styles, change):
    return change(package(body, styles=styles))


def style_cases():
    styled = lambda name, label, count=30, seed=0, **parts: tp(label, count, seed, style=style(name), **parts)
    chain = (pstyle('ChainA', ppr=pp(spacing=spacing(before=120, after=240), ind=ind(left=720, right=360)), rpr=ARIAL)
             + pstyle('ChainB', base='ChainA', ppr=pp(spacing=spacing(line=360, lineRule='auto'), ind=ind(hanging=360)),
                      rpr=size(20))
             + pstyle('ChainC', base='ChainB', ppr=pp(spacing=spacing(after=0), ind=ind(left=1440)), rpr='<w:b/>')
             + pstyle('ChainD', base='ChainC', ppr=pp(ind=ind(firstLine=500), jc=jc('both')), rpr='<w:b w:val="0"/><w:i/>'))
    yield 'based-on-chain', package(''.join(
        styled(f'Chain{c}', f'Style {c}{i}', 40, i) for i in range(2) for c in 'ABCD') + para(text('Normal last', 30)), styles=chain)
    loose = pstyle('Loose', base='', rpr='<w:i/>') + pstyle('Based', rpr='<w:i/>')
    body = para(text('Normal paragraph', 40)) + styled('Loose', 'Not based on Normal', 40, 2) + styled('Based', 'Based on Normal', 40, 4)
    yield 'defaults-against-normal', package_with(body * 2, loose, lambda p: normal(defaults(
        p, 20, spacing(before=0, after=200, line=276, lineRule='auto')), spacing(after=60), ARIAL + size(26)))
    cell_rows = tr(tc(text('Table cell', 14), 4680) + tc(text('Second cell', 5), 4680)) * 2
    around = lambda table: para(text('Before', 14)) + table + para(text('After', 14, 3))
    plain = tbl(cell_rows, (4680, 4680))
    with_style = tbl(cell_rows, (4680, 4680), name='Probe', borders='', look=look())
    tight = table_style(ppr=spacing(after=0, line=240, lineRule='auto'))
    loose_defaults = spacing(before=0, after=160, line=259, lineRule='auto')
    yield 'table-style-over-defaults', package_with(around(with_style) + plain + para('Last'), tight,
                                                    lambda p: defaults(p, 22, loose_defaults))
    yield 'table-style-over-normal', package_with(around(with_style) + plain + para('Last'), tight,
                                                  lambda p: normal(p, loose_defaults, size(22)))
    sized = table_style(ppr=spacing(before=60, after=60) + jc('center'), rpr=ARIAL + size(20))
    yield 'table-style-font-size-defaults', package_with(around(with_style) + para('Last'), sized, lambda p: defaults(p, 20))
    yield 'table-style-font-size-normal', package_with(around(with_style) + para('Last'), sized, lambda p: normal(p, '', size(22)))
    yield 'table-style-font-size-normal-24', package_with(around(with_style) + para('Last'), sized, lambda p: normal(p, '', size(24)))
    linked = (pstyle('Linked', link='LinkedChar', ppr=spacing(after=200), rpr=ARIAL + '<w:b/>' + size(28))
              + cstyle('LinkedChar', ARIAL + '<w:b/>' + size(28), link='Linked'))
    yield 'linked-character', package(
        styled('Linked', 'Linked as paragraph', 20)
        + para(run(text('Plain lead', 10) + ' ') + run(text('linked as character', 8, 3), cs('LinkedChar')) + run(text(' tail', 12, 5)))
        + para(run(text('Linked twice', 10)) + run(text(' inner', 8, 3), cs('LinkedChar')) + run(' outer'),
               style('Linked')), styles=linked)
    toggles = (pstyle('BoldPara', rpr='<w:b/>') + pstyle('ItalicPara', base='BoldPara', rpr='<w:i/>')
               + pstyle('CapsPara', rpr='<w:caps/>') + cstyle('BoldChar', '<w:b/>') + cstyle('ItalicChar', '<w:i/>')
               + cstyle('BothChar', '<w:i/>', base='BoldChar') + cstyle('CapsChar', '<w:caps/>')
               + cstyle('SmallChar', '<w:smallCaps/>') + cstyle('OffChar', '<w:b w:val="0"/>'))

    def toggled(*names, tag='T'):
        body = ''
        for p_index, name in enumerate(names):
            for index, character in enumerate(('BoldChar', 'ItalicChar', 'BothChar', 'OffChar', 'CapsChar', 'SmallChar')):
                body += para(run(f'{tag}{p_index}{index} lead words ') + run(words(6, index) + ' ', cs(character))
                             + run(words(4, index + 2) + ' ', cs(character, '<w:b/>')) + run('tail words'),
                             style(name) if name else '')
        return body

    yield 'toggle-paragraph-character', package(toggled('', 'BoldPara', 'ItalicPara', 'CapsPara'), styles=toggles)
    yield 'toggle-defaults-bold', package_with(toggled('', 'BoldPara'), toggles,
                                               lambda p: swap(p, '<w:sz w:val="24"/><w:szCs', '<w:b/><w:sz w:val="24"/><w:szCs'))
    bold_table = table_style(rpr='<w:b/>')
    cell = toggled('', 'BoldPara', tag='C')
    yield 'toggle-table-style', package(around(tbl(tr(tc(cell, FULL)), (FULL,), name='Probe', borders='', look=look())),
                                        styles=toggles + bold_table)
    levels = (lvl(0, 'decimal', '%1.', linked='NumOne', indent=ind(left=720, hanging=720))
              + lvl(1, 'decimal', '%1.%2', linked='NumTwo', indent=ind(left=1440, hanging=720)))
    number_styles = (pstyle('NumOne', ppr=num() + spacing(before=120))
                     + pstyle('NumTwo', ppr=num(1) + spacing(before=60))
                     + pstyle('NumOneIndent', base='NumOne', ppr=ind(left=2160, hanging=360))
                     + pstyle('NumNone', base='NumOne', ppr='<w:numPr><w:numId w:val="0"/></w:numPr>')
                     + pstyle('NumInside', ppr=num() + ind(left=360, hanging=360)))
    body = (styled('NumOne', 'One') + styled('NumTwo', 'Two', 30, 2) + styled('NumTwo', 'Two direct', 30, 4, ind=ind(left=360, hanging=0))
            + styled('NumOneIndent', 'Derived indent', 30, 5) + styled('NumNone', 'Derived none', 30, 6)
            + styled('NumInside', 'Style with both', 30, 7) + styled('NumInside', 'Direct number', 30, 8, num=num(0))
            + styled('NumOne', 'Direct zero', 30, 9, num=num(0, 0)) + styled('NumOne', 'Direct first line', 30, 1, ind=ind(firstLine=300))
            + styled('NumTwo', 'Two last', 30, 3))
    yield 'numbering-indents', package(body, styles=number_styles, numbering=numbering(levels))
    tabbed = (pstyle('TabsA', ppr=tabs(('left', 1000), ('left', 3000), ('right', 9000, 'dot')))
              + pstyle('TabsB', base='TabsA', ppr=tabs(('clear', 1000), ('left', 2000))))
    entry = lambda label: run(label) + TAB + run('one') + TAB + run('two') + TAB + run('three') + TAB + run('four')
    yield 'tabs-inherited', package(
        para(entry('A'), style('TabsA')) + para(entry('B'), style('TabsB'))
        + para(entry('C'), style('TabsB') + tabs(('clear', 3000), ('center', 5000)))
        + para(entry('D'), style('TabsA') + tabs(('clear', 9000))) + para(entry('E')), styles=tabbed)
    body = ''
    for i in range(11):
        body += styled(f'Heading{i % 3 + 1}', f'Heading {i}', 3 + i % 3 * 8, i) + tp(f'Body {i}', 50, i, spacing=spacing(after=120))
        if i % 4 == 1:
            body += styled('Heading1', f'Heading {i} upper', 2) + styled('Heading2', f'Heading {i} lower', 2)
    yield 'heading-outline', package(body, styles=HEADINGS)
    sizes = cstyle('Big', size(40)) + cstyle('BigCourier', COURIER, base='Big') + pstyle('Small', rpr=size(16))
    yield 'character-style-sizes', package(''.join(
        para(run(f'Size {i} lead ') + run('big words ', cs('Big')) + run('courier words ', cs('BigCourier'))
             + run('direct twelve ', cs('Big', size(24))) + run(words(20, i)), style('Small') if i % 2 else '') for i in range(6)),
        styles=sizes)

    # Follow-ups: which of hanging and firstLine wins, numbering named by a
    # style, and table styles against Normal and the document defaults.
    first_line, hanging = ind(left=1000, firstLine=400), ind(left=1000, hanging=400)
    mixes = ''.join(pstyle(name, base=base, ppr=value) for name, base, value in (
        ('Hang', 'Normal', hanging), ('First', 'Normal', first_line), ('HangFirst', 'Hang', ind(firstLine=200)),
        ('FirstHang', 'First', ind(hanging=200)), ('HangZero', 'Hang', ind(firstLine=0)), ('FirstZero', 'First', ind(hanging=0))))
    yield 'indent-inheritance', package(''.join(
        styled(name, name, 30, i) for i, name in enumerate(('Hang', 'First', 'HangFirst', 'FirstHang', 'HangZero', 'FirstZero')))
        + styled('Hang', 'Hang direct first', 30, 7, ind=ind(firstLine=200)) + styled('First', 'First direct hanging', 30, 8, ind=ind(hanging=200)),
        styles=mixes)
    unlinked = lvl(0, 'decimal', '%1.', indent=ind(left=720, hanging=720)) + lvl(1, 'decimal', '%1.%2', indent=ind(left=1440, hanging=720))
    yield 'numbering-unlinked-level', package(
        ''.join(styled(name, name, 30, i) for i, name in enumerate(('NumInside', 'NumBare', 'NumInside', 'NumBare'))),
        styles=pstyle('NumInside', ppr=num() + ind(left=360, hanging=360)) + pstyle('NumBare', ppr=num()), numbering=numbering(unlinked))
    for points in (21, 22, 24, 28):
        yield f'table-style-size-defaults-{points}', package_with(around(with_style) + para('Last'), sized, lambda p: defaults(p, points))
    yield 'table-style-size-normal-20', package_with(around(with_style) + para('Last'), table_style(rpr=size(28)), lambda p: normal(p, '', size(20)))
    yield 'table-style-font-against-normal', package_with(
        around(with_style) + para('Last'), table_style(rpr=ARIAL + '<w:b/>', ppr=jc('center')), lambda p: normal(p, jc('right'), COURIER + '<w:i/>'))
    caps_table = table_style(rpr='<w:caps/>')
    yield 'toggle-table-style-caps', package(around(tbl(tr(tc(toggled('', 'CapsPara', tag='C'), FULL)), (FULL,), name='Probe', borders='', look=look())),
                                             styles=toggles + caps_table)
    plain_table = table_style(rpr=size(24))
    yield 'toggle-table-style-none', package(around(tbl(tr(tc(toggled('', 'BoldPara', tag='C'), FULL)), (FULL,), name='Probe', borders='', look=look())),
                                             styles=toggles + plain_table)


# --- business documents

def note(index, label):
    mark = '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>'
    return f'<w:footnote w:id="{index}">{para(mark + run(" " + label), style("FootnoteText"))}</w:footnote>'


def cite(index):
    return f'<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="{index}"/></w:r>'


BUSINESS = HEADINGS + (
    pstyle('Title', title='Title', ppr=pp(spacing=spacing(after=240), jc=jc('center')), rpr=ARIAL + '<w:b/>' + size(40))
    + pstyle('BodyText', title='Body Text', ppr=pp(spacing=spacing(after=140, line=264, lineRule='auto'), jc=jc('both')))
    + pstyle('Clause1', ppr=pp(**KEEP, num=num(0), spacing=spacing(before=240, after=80)), rpr='<w:b/><w:caps/>')
    + pstyle('Clause2', ppr=pp(num=num(1), spacing=spacing(after=80), jc=jc('both')))
    + pstyle('Clause3', ppr=pp(num=num(2), spacing=spacing(after=60), jc=jc('both')))
    + pstyle('Bullet', ppr=pp(num=num(0, 2), spacing=spacing(after=60), contextual='<w:contextualSpacing/>'))
    + pstyle('FootnoteText', title='footnote text', rpr=size(20)))
CLAUSES = numbering(
    lvl(0, 'decimal', '%1.', linked='Clause1', indent=ind(left=720, hanging=720))
    + lvl(1, 'decimal', '%1.%2', linked='Clause2', indent=ind(left=720, hanging=720))
    + lvl(2, 'lowerLetter', '(%3)', linked='Clause3', indent=ind(left=1440, hanging=720)),
    lvl(0, 'bullet', '-', linked='Bullet', indent=ind(left=720, hanging=360)))
SENTENCES = (
    'The supplier shall deliver the goods described in the schedule on or before the agreed date.',
    'Payment falls due thirty days after receipt of a correct invoice, without any deduction.',
    'Neither party is liable for a delay caused by events beyond its reasonable control.',
    'Each notice under this agreement must be given in writing and takes effect on receipt.',
    'The customer inspects the goods promptly and reports any visible defect within ten days.',
    'All drawings, data and other documents remain the property of the party that provided them.',
    'This clause continues to apply after the end of the agreement for a period of three years.',
    'A change to the scope of work is valid only when both parties have signed a change order.')


def sentences(count, seed=0):
    return ' '.join(SENTENCES[(seed + i * 3) % len(SENTENCES)] for i in range(count))


def business_document_cases():
    s = lambda name, content, **parts: para(content, pp(style=style(name), **parts))
    footer = stories(footer1=para(run('Page ') + field('PAGE') + run(' of ') + field('NUMPAGES'), jc('center')))
    foot = reference('footer', 'footer1')
    titles = ('Definitions', 'Delivery', 'Price and payment', 'Warranty', 'Liability', 'Confidentiality', 'Term', 'General')
    body = s('Title', 'Supply Agreement') + s('BodyText', 'This agreement is made between Northwind Parts Limited (the Supplier) '
                                              'and Contoso Works Limited (the Customer). ' + sentences(2))
    for i, title in enumerate(titles):
        body += s('Clause1', title)
        for j in range(2 + i % 2):
            body += s('Clause2', sentences(1 + (i + j) % 3, i + j))
        if i in (1, 4):
            body += ''.join(s('Clause3', sentences(1, i + j)) for j in range(3))
    widths = (900, 4500, 1400, 2560)
    cells = (('No.', 'Description', 'Quantity', 'Amount'), ('1', 'Steel brackets, galvanised, pack of one hundred pieces', '12', '1,440.00'),
             ('2', 'Delivery to the main warehouse', '1', '85.50'), ('3', 'Installation guide', '12', '0.00'),
             ('', 'Total', '', '1,525.50'))
    schedule = tbl(''.join(tr(''.join(tc(para(run(value, '<w:b/>' if r in (0, 4) else ''), jc('right') if c > 1 else ''), widths[c])
                                      for c, value in enumerate(values)), HEADER if r == 0 else CANT)
                           for r, values in enumerate(cells)), widths)
    stops = tabs(('left', 4320, 'underscore'), ('left', 5040), ('left', 9360, 'underscore'))
    sign = ''.join(para(run(left) + TAB + TAB + run(right) + TAB, pp(**KEEP, tabs=stops, spacing=spacing(before=480)))
                   for left, right in (('Signed: ', 'Signed: '), ('Name: ', 'Name: '), ('Date: ', 'Date: ')))
    contract = body + s('Heading2', 'Schedule') + schedule + s('Heading2', 'Signatures') + sign
    yield 'contract', package(contract, sect(references=foot), styles=BUSINESS, numbering=CLAUSES, stories=footer)

    report = s('Title', 'Quarterly Report')
    for i, title in enumerate(('Summary', 'Market', 'Operations', 'Outlook')):
        report += s('Heading1', f'{i + 1} {title}') + s('BodyText', run(sentences(3, i)) + cite(i + 2) + run(' ' + sentences(2, i + 4)))
        report += s('Heading2', f'{i + 1}.1 Findings') + ''.join(s('Bullet', sentences(1 + j % 2, i + j)) for j in range(4))
        report += s('BodyText', sentences(4, i + 1))
    figures = (2340,) * 4
    table = tbl(''.join(tr(''.join(tc(para(value, jc('right') if c else ''), 2340) for c, value in enumerate(values)),
                           HEADER if r == 0 else '') for r, values in enumerate(
        [('Region', 'First', 'Second', 'Change')] + [(name, f'{i * 311 + 900:,}', f'{i * 377 + 950:,}', f'{i * 1.5 + 2:.1f}%')
                                                     for i, name in enumerate(('North', 'South', 'East', 'West', 'Overseas'))])), figures)
    notes = {'footnotes': ''.join(note(i + 2, sentences(1 + i % 2, i + 2)) for i in range(4))}
    two = ''.join(s('BodyText', sentences(4, i)) for i in range(4))
    yield 'report', package(report + s('Heading2', 'Figures') + table + '<w:p/>' + brk(references=foot)
                            + two + brk(kind='continuous', cols=cols(2)) + s('Heading1', 'Closing') + s('BodyText', sentences(5)),
                            sect(kind='continuous'), styles=BUSINESS, numbering=CLAUSES, stories=footer, notes=notes)

    address = ''.join(para(line) for line in ('Northwind Parts Limited', '12 Harbour Street', 'Bristol BS1 4XX'))
    letter = (''.join(para(line, jc('right')) for line in ('Contoso Works Limited', '4 Mill Lane', 'Leeds LS1 2YY'))
              + tp('3 March 2025', spacing=spacing(before=480, after=480)) + address
              + tp('Dear Sir or Madam,', spacing=spacing(before=480, after=200))
              + para(run('Re: Order 4471', '<w:b/><w:u w:val="single"/>'), spacing(after=200))
              + ''.join(para(sentences(4, i), pp(spacing=spacing(after=200), ind=ind(firstLine=360))) for i in range(8))
              + para('Yours faithfully,', pp(**KEEP, spacing=spacing(before=240, after=960)))
              + para('A. Writer', pp(**KEEP)) + para('Purchasing Manager') + para('Enclosures: 2', spacing(before=480)))
    first = stories(header1=para(run('Contoso Works Limited') + TAB + TAB + run('Page ') + field('PAGE'),
                                 tabs(('center', 4680), ('right', 9360))), header2='<w:p/>')
    yield 'letter', package(letter, sect(references=reference('header', 'header1') + reference('header', 'header2', 'first'), title=True),
                            stories=first)

    box = run('[ ]', COURIER)
    tick = lambda *labels: ''.join(box + run(f' {label}') + TAB for label in labels)
    choice = tabs(('left', 2400), ('left', 4800), ('left', 7200))
    line = tabs(('right', 9360, 'underscore'))
    form = s('Title', 'Application Form')
    for part in range(1, 5):
        form += s('Heading2', f'Part {part}')
        form += ''.join(para(run(label) + TAB, pp(tabs=line, spacing=spacing(before=160)))
                        for label in ('Full name ', 'Address ', 'Telephone '))
        form += para(run(f'Question {part}: ' + sentences(1, part)), pp(**KEEP, spacing=spacing(before=200, after=80)))
        form += para(tick('Yes', 'No', 'Not known'), pp(tabs=choice, ind=ind(left=360)))
        form += tbl(tr(tc(f'Item {part}', 3000) + tc('Answer', 6360), height(400))
                    + ''.join(tr(tc(para(box + run(f' Option {part}{j}')), 3000) + tc(sentences(j % 2 + 1, part + j) if j else '<w:p/>', 6360),
                                 CANT + height(600)) for j in range(3)), (3000, 6360))
    yield 'form', package(form + para(run('Signature ') + TAB, pp(tabs=line, spacing=spacing(before=600))), sect(references=foot),
                          styles=BUSINESS, stories=footer)

    minutes = s('Title', 'Minutes of the Meeting') + para(run('Present:') + TAB + run(words(24)), pp(tabs=tabs(('left', 1800)),
                                                                                                    ind=ind(left=1800, hanging=1800)))
    minutes += para(run('Apologies:') + TAB + run(words(6, 4)), pp(spacing=spacing(after=240), tabs=tabs(('left', 1800)),
                                                                  ind=ind(left=1800, hanging=1800)))
    widths = (700, 6460, 2200)
    rows = tr(''.join(tc(para(run(value, '<w:b/>')), widths[c], '<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>')
                      for c, value in enumerate(('No.', 'Discussion', 'Action'))), HEADER)
    for i in range(14):
        talk = para(run(f'Topic {i + 1}', '<w:b/>'), pp(**KEEP)) + para(sentences(1 + i % 4, i), spacing(after=80))
        rows += tr(tc(str(i + 1), 700) + tc(talk, 6460) + tc(text('Owner', 2, i), 2200, valign('bottom')), CANT if i % 3 == 0 else '')
    yield 'minutes', package(minutes + tbl(rows, widths) + para('The meeting closed at noon.', spacing(before=240)),
                             sect(references=foot), styles=BUSINESS, stories=footer)

    invoice_style = table_style(ppr=spacing(before=40, after=40), conditions=(
        ('firstRow', '', ARIAL + '<w:b/>', '<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>'), ('lastRow', '', '<w:b/>', ''),
        ('lastCol', jc('right'), '', '')))
    totals = tbl(''.join(tr(tc(name, 1800) + tc(para(value, jc('right')), 1500)) for name, value in (
        ('Net', '9,350.00'), ('Tax 20%', '1,870.00'), ('Due', '11,220.00'))), (1800, 1500), align=jc('right'))
    head = tbl(tr(tc(address, 5400) + tc(''.join(para(v, jc('right')) for v in ('Invoice 2025-117', 'Order 4471')), 3960)),
               (5400, 3960), borders='')
    goods = tbl(''.join(tr(''.join(tc(value, width) for value, width in zip(values, (1200, 5760, 2400)))) for values in
                        [('Code', 'Goods', 'Amount')] + [(f'A-{i:03d}', text('Goods', 4 + i % 5 * 3, i), f'{i * 13.25:,.2f}')
                                                         for i in range(1, 36)] + [('', 'Total', '9,350.00')]),
                (1200, 5760, 2400), name='Probe', borders='', look=look(firstRow=1, lastRow=1, lastColumn=1))
    yield 'invoice', package(s('Title', 'Invoice') + head + '<w:p/>' + goods + '<w:p/>' + totals + para(sentences(3), spacing(before=240)),
                             sect(references=foot), styles=BUSINESS + invoice_style, stories=footer)

    # Follow-ups: a tab to a stop at the hanging indent before a long run, and
    # a Latin line whose closing mark passes the margin.
    for name, stop in (('explicit', tabs(('left', 1800))), ('default', ''), ('beyond', tabs(('left', 2100)))):
        yield f'tab-hanging-{name}', package(''.join(
            para(run(label) + TAB + run(words(count, count)), pp(tabs=stop, ind=ind(left=1800, hanging=1800)))
            for label, count in (('Short:', 5), ('Wraps:', 24), ('Much longer label:', 24), ('A:', 40))))

    def marked(marks, align, properties=''):
        body = ''
        for mark in marks:
            for shift in (-1.0, 0.5, 2.5, 4.5, 6.5):
                base = 'beta kappa omega delta epsilon sigma alpha theta'
                available = round((measured(base) - shift) * 20)
                body += para(base + mark + ' gamma lambda', properties + ind(right=FULL - available) + jc(align))
        return package(body)

    for align in ('both', 'left', 'center', 'right', 'distribute'):
        yield f'hang-period-comma-{align}', marked('.,', align)
    yield 'hang-marks-both', marked(';:!?)]', 'both')
    yield 'hang-marks-both-2', marked(('"', "'", '\u2019', '\u201d', '-', '\u2026', '%', '..', '.)', '.\u201d'), 'both')
    yield 'hang-period-both-overflow-off', marked('.,', 'both', '<w:overflowPunct w:val="0"/>')


# --- Japanese text

MINCHO = '<w:rFonts w:ascii="MS Mincho" w:hAnsi="MS Mincho" w:eastAsia="MS Mincho"/>'
GOTHIC = '<w:rFonts w:ascii="MS Gothic" w:hAnsi="MS Gothic" w:eastAsia="MS Gothic"/>'
JA = '\u65e5\u672c\u8a9e\u306e\u6587\u7ae0\u3092\u7d44\u3080\u3068\u304d\u306f'
NEXT = '\u884c\u306e\u7d42\u308f\u308a\u3068\u59cb\u3081\u306b\u6c17\u3092\u4ed8\u3051\u308b'
MARKS = '\u3001\u3002\uff0c\uff0e\u300d\uff09\u30fc\u3063\u3083\u3005\uff01\uff1f\u30fb\u2026'
OPENERS = '\u300c\uff08\u300e\u3014\uff3b'


def japanese(parts, sz=21):
    parts = swap(parts, 'w:eastAsia="Times New Roman"', 'w:eastAsia="MS Mincho"')
    parts = swap(parts, 'w:eastAsia="en-US"', 'w:eastAsia="ja-JP"')
    return defaults(parts, sz)


def fill(count, seed=0):
    source = (JA + NEXT) * 12
    return source[seed % len(JA):][:count]


# 468 pt hold 44 characters of 10.5 pt and 6 pt.
def line_end(marks, properties='', tail=20, fit=44):
    """Each mark just before, at and after the end of the first line."""
    return ''.join(para(fill(fit - 2 + shift, index) + mark + fill(tail, index + 3), properties)
                   for index, mark in enumerate(marks) for shift in (0, 1, 2))


def controlled(value):
    return TABSTOP + attrs('characterSpacingControl', val=value)


def ruby(base, top, align='distributeSpace', raised=18, small_size=10):
    font = '<w:rFonts w:eastAsia="MS Mincho" w:hint="eastAsia"/>'
    return (f'<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="{align}"/><w:hps w:val="{small_size}"/><w:hpsRaise w:val="{raised}"/>'
            f'<w:hpsBaseText w:val="21"/><w:lid w:val="ja-JP"/></w:rubyPr><w:rt>{run(top, font + size(small_size))}</w:rt>'
            f'<w:rubyBase>{run(base, font)}</w:rubyBase></w:ruby></w:r>')


def japanese_text_cases():
    both = pp(jc=jc('both'))
    yield 'kinsoku-closing', japanese(package(line_end(MARKS)))
    yield 'kinsoku-closing-justified', japanese(package(line_end(MARKS, both)))
    yield 'kinsoku-opening', japanese(package(line_end(OPENERS)))
    yield 'kinsoku-off', japanese(package(line_end(MARKS[:6] + OPENERS[:2], pp(kinsoku='<w:kinsoku w:val="0"/>'))))
    yield 'hanging-off', japanese(package(line_end(MARKS[:6], pp(overflow='<w:overflowPunct w:val="0"/>'))))
    yield 'hanging-off-justified', japanese(package(line_end(MARKS[:6], pp(overflow='<w:overflowPunct w:val="0"/>', jc=jc('both')))))
    dense = ('\u300c' + fill(5) + '\u300d\u3001\uff08' + fill(4, 2) + '\uff09\u3002') * 9
    pairs = (para(dense) + para(dense, both) + para('\u300c\u300e' + fill(6) + '\u300f\u300d\u3002\u300c' + fill(5, 2) + '\u300d\u3001\u3001\u3002\u3002'
                                                  + fill(30, 4)) + para('\uff08\u300c' + fill(50, 1) + '\u300d\uff09' + fill(20), both))
    for value in ('doNotCompress', 'compressPunctuation', 'compressPunctuationAndJapaneseKana'):
        yield f'spacing-control-{value.lower()}', japanese(package(pairs, settings=controlled(value)))
    yield 'compress-line-end', japanese(package(line_end(MARKS[:6], both), settings=controlled('compressPunctuation')))
    mixed = fill(8) + ' 123 abc ' + fill(6, 2) + '\uff11\uff12\uff13' + fill(5, 3) + '456ABC' + fill(7, 4) + '\uff21\uff22' + '7.5%' + fill(40, 1)
    yield 'mixed-width', japanese(package(para(mixed) + para(mixed, both) + para(run(mixed, GOTHIC)) + para(run(mixed, MINCHO))
                                          + para(run(mixed, ARIAL))))
    yield 'mixed-width-no-auto-space', japanese(package(
        para(mixed, pp(auto_de='<w:autoSpaceDE w:val="0"/>', auto_dn='<w:autoSpaceDN w:val="0"/>'))
        + para(mixed, pp(auto_de='<w:autoSpaceDE w:val="0"/>')) + para(mixed, pp(auto_dn='<w:autoSpaceDN w:val="0"/>'))
        + para(mixed, pp(auto_de='<w:autoSpaceDE w:val="0"/>', auto_dn='<w:autoSpaceDN w:val="0"/>', jc=jc('both')))))
    word, kana = '\u6f22\u5b57', '\u304b\u3093\u3058'
    ruby_body = ''.join(para(run(fill(10, i)) + ruby(word, kana, align) + run(fill(30, i + 2)) + ruby('\u884c', '\u304e\u3087\u3046', align)
                             + run(fill(20, i + 1))) for i, align in enumerate(
        ('center', 'distributeLetter', 'distributeSpace', 'left', 'right')))
    yield 'ruby', japanese(package(ruby_body + para(fill(60))))
    marks = ('dot', 'comma', 'circle', 'underDot')
    yield 'emphasis-marks', japanese(package(''.join(
        para(run(fill(8, i)) + run(fill(6, i + 2), attrs('em', val=mark)) + run(fill(40, i + 1))) + para(fill(50, i))
        for i, mark in enumerate(marks))))
    grid = lambda kind, pitch, extra='': sect(grid=f'<w:docGrid w:type="{kind}" w:linePitch="{pitch}"{extra}/>')
    sizes = ''.join(para(run(fill(6, i)) + run(fill(6, i + 1), size(sz)) + run(' Latin ') + run(fill(30, i + 2)))
                    for i, sz in enumerate((16, 21, 24, 28, 36, 48)))
    yield 'grid-sizes-360', japanese(package(sizes + para(fill(120)), grid('lines', 360)))
    aligned = ''.join(para(run(fill(6, i)) + run(fill(5, i + 1), size(40)) + run(' Latin ' + fill(8, i + 2)),
                           pp(align=attrs('textAlignment', val=value)))
                      for i, value in enumerate(('auto', 'top', 'center', 'baseline', 'bottom')))
    yield 'text-alignment-grid', japanese(package(aligned + para(fill(60)), grid('lines', 360)))
    yield 'text-alignment-no-grid', japanese(package(aligned + para(fill(60))))
    yield 'grid-chars', japanese(package(line_end(MARKS[:4]) + para(mixed) + para(mixed, both),
                                         grid('linesAndChars', 360, ' w:charSpace="1024"')))
    formats = ('decimalFullWidth', 'decimalFullWidth2', 'aiueo', 'aiueoFullWidth', 'iroha', 'irohaFullWidth', 'japaneseCounting',
               'japaneseLegal', 'japaneseDigitalTenThousand', 'decimalEnclosedCircle', 'ideographDigital', 'ideographTraditional')
    for half, chosen in enumerate((formats[:6], formats[6:])):
        levels = [lvl(0, name, '%1.', indent=ind(left=840, hanging=840)) for name in chosen]
        body = ''.join(para(name) + ''.join(para(fill(8 + i, i), num(0, number + 1)) for i in range(12))
                       for number, name in enumerate(chosen))
        yield f'numbering-{half + 1}', japanese(package(body, numbering=numbering(*levels)))
    yield 'vertical-in-table', japanese(package(
        para(fill(20)) + tbl(''.join(tr(''.join(tc(para(run(fill(n, r + c), GOTHIC if c == 1 else '')), 3120, valign(v))
                                               for c, (n, v) in enumerate(((8, 'top'), (60, 'center'), (20, 'bottom')))), height(900))
                                     for r in range(4)), (3120,) * 3) + para(fill(60)), grid('lines', 360)))

    # Follow-ups: hanging marks by alignment, two closing marks, long number
    # sequences, and one emphasis mark per document.
    for align in ('center', 'right', 'distribute'):
        yield f'hanging-{align}', japanese(package(line_end(MARKS[:2], pp(jc=jc(align)))))
    yield 'hanging-left-compressed', japanese(package(line_end(MARKS[:4]), settings=controlled('compressPunctuation')))
    yield 'hanging-left-single', japanese(package(line_end(MARKS[:4], pp(jc=jc('left')))))
    twins = ('\uff09\u3002', '\u300d\u3001', '\u3002\u300d', '\u3001\u3001')
    yield 'hanging-two-marks-justified', japanese(package(line_end(twins, both)))
    yield 'hanging-two-marks-left', japanese(package(line_end(twins)))
    yield 'kana-compression', japanese(package(para(fill(120), both) + para(('\u3042\u3044\u3046\u3048\u304a' * 20), both) + para('\u6f22\u5b57' * 60, both),
                                               settings=controlled('compressPunctuationAndJapaneseKana')))
    for name in ('japaneseLegal', 'ideographTraditional', 'ideographZodiac', 'japaneseDigitalTenThousand'):
        for start in (1, 95):
            body = ''.join(para(fill(6, i), num(0)) for i in range(30))
            yield f'sequence-{name.lower()}-{start}', japanese(package(body, numbering=numbering(
                lvl(0, name, '%1.', start=start, indent=ind(left=1260, hanging=1260)))))
    for mark in marks:
        yield f'emphasis-{mark.lower()}', japanese(package(para(fill(20)) + ''.join(
            para(run(fill(8, i)) + run(fill(6, i + 2), attrs('em', val=mark)) + run(fill(40, i + 1))) for i in range(2)) + para(fill(20))))
