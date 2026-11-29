"""Generate Word probes for text that flows between unequal columns."""
import generate_windows_edge_cases as edge
from generate_windows_edge_cases import run
from generate_windows_page_break_cases import MODES, text_run

PREFIX = 'unequal-column-flow-'
LINE = '<w:spacing w:line="280" w:lineRule="exact"/>'
NO_WIDOW = '<w:widowControl w:val="0"/>'
COLUMN_BREAK = '<w:br w:type="column"/>'
LINE_BREAK = '<w:br/>'
WORDS = ('Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda '
         'mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega.')


def section(widths):
    columns = ''.join(
        f'<w:col w:w="{width}" w:space="{400 if index + 1 < len(widths) else 0}"/>'
        for index, width in enumerate(widths)
    )
    return ('<w:pgSz w:w="8000" w:h="3880"/>'
            '<w:pgMar w:top="1200" w:right="1000" w:bottom="1200" w:left="1000"'
            ' w:header="600" w:footer="600" w:gutter="0"/>'
            f'<w:cols w:num="{len(widths)}" w:equalWidth="0" w:space="400">{columns}</w:cols>')


def cases():
    fill = edge.para(text_run('HEAD ONE', LINE_BREAK, 'HEAD TWO', LINE_BREAK,
                              'HEAD THREE', LINE_BREAK, 'HEAD FOUR'), NO_WIDOW + LINE)
    tail = edge.para(run('TAIL'), NO_WIDOW + LINE)
    mixed = run('Alpha: beta (gamma) delta? ') + run(WORDS, '<w:b/><w:sz w:val="28"/>')
    positional_tab = '<w:tabs><w:tab w:val="right" w:pos="1560"/></w:tabs>'
    tabbed = text_run('TAG', '<w:tab/>', 'Field value', COLUMN_BREAK, 'KEY',
                      '<w:tab/>', 'Next field')
    return {
        'narrow-wide': ((1800, 3800), fill + edge.para(run(WORDS), NO_WIDOW + LINE) + tail),
        'wide-narrow': ((3800, 1800), fill + edge.para(run(WORDS), NO_WIDOW + LINE) + tail),
        'widow-narrow-wide': ((1800, 3800), fill + edge.para(run(WORDS), LINE) + tail),
        'three-columns-mixed': ((1350, 2200, 1650), fill + edge.para(mixed, NO_WIDOW + LINE) + tail),
        'explicit-after-automatic': (
            (1800, 3800),
            fill + edge.para(text_run(WORDS, COLUMN_BREAK, 'AFTER COLUMN'), NO_WIDOW + LINE) + tail,
        ),
        'positioned-tab-after-break': (
            (1800, 3800), edge.para(tabbed, NO_WIDOW + LINE + positional_tab) + tail,
        ),
    }


def aligned_edge_cases():
    return {
        f'{kind}-tab-inside-edge': (
            (1800, 3800),
            edge.para(text_run('TAG', '<w:tab/>', field),
                      NO_WIDOW + LINE + f'<w:tabs><w:tab w:val="{kind}" w:pos="{stop}"/></w:tabs>'),
        )
        for kind, field, stop in (('center', 'Field value', 1500), ('decimal', '12345.67', 1600))
    }


def aligned_tab_cases(fields, stops, suffix):
    return {
        f'{kind}-{suffix}': (
            (6000,),
            ''.join(
                edge.para(
                    text_run('TAG', '<w:tab/>', field),
                    NO_WIDOW + LINE + '<w:ind w:right="4200"/>'
                    f'<w:tabs><w:tab w:val="{kind}" w:pos="{stop}"/></w:tabs>',
                )
                for stop in stops
            ),
        )
        for kind, field in fields
    }


def aligned_overhang_cases():
    return aligned_tab_cases(
        (('right', 'Field value'), ('center', 'Field value'), ('decimal', '12345.67')),
        (1799, 1800, 2600), 'tab-at-or-beyond-edge',
    )


def long_aligned_overhang_cases():
    field = 'Field value before another part'
    return aligned_tab_cases(
        (('right', field), ('center', field), ('decimal', '12345.6712345.6712345.67')),
        (1800, 2300, 2600), 'long-tab-at-or-beyond-edge',
    )


def wrapped_aligned_tab_cases():
    stops = (900, 1280, 1600, 1799)
    phrase = 'Field value before another part'
    unbroken = 'ABCDEFGHIJKLMNOPQRST AV'
    return aligned_tab_cases(
        (('right', phrase), ('center', phrase)), stops, 'long-tab-inside-edge',
    ) | aligned_tab_cases(
        (('right', unbroken), ('center', unbroken)), stops, 'unbroken-tab-inside-edge',
    )


def wrapped_decimal_tab_cases():
    stops = (900, 1100, 1600, 1799)
    fields = {
        'number': '12345.67 and another number',
        'letters': 'ABCDEF before another part',
        'numbers': '123 456.78 90.12 3456.78',
    }
    return {
        name: fixture
        for example, field in fields.items()
        for name, fixture in aligned_tab_cases(
            (('decimal', field),), stops, f'{example}-tab-inside-edge',
        ).items()
    }


def unbroken_decimal_tab_cases():
    stops = (600, 900, 1600, 1799)
    fields = {
        'late-point': '12345.6712345.6712345.67',
        'early-point': '1.23456789012345678901234567890',
        'integer': '123456789012345678901234',
        'integer-with-suffix': '123456789012345678901234 words',
    }
    return {
        name: fixture
        for example, field in fields.items()
        for name, fixture in aligned_tab_cases(
            (('decimal', field),), stops, f'{example}-unbroken-tab-inside-edge',
        ).items()
    }


def narrow_latin_bracket_cases():
    samples = ('Alpha: beta (gamma) delta?', 'Alpha: beta [gamma] delta?',
               'Alpha: beta {gamma} delta?', 'Alpha: beta (gamma delta) epsilon',
               'Alpha: beta (gamma)')

    def content(text, split):
        if split and '(' in text:
            boundary = text.index('(') + 1
            return run(text[:boundary]) + run(text[boundary:], '<w:b/>')
        return run(text)

    return {
        f'narrow-latin-brackets-{name}': (
            (6000,),
            ''.join(
                edge.para(content(text, split),
                          NO_WIDOW + LINE + f'<w:ind w:right="{6000 - width}"/>' + kinsoku)
                for width in (750, 1040)
                for text in samples
            ),
        )
        for name, kinsoku, split in (
            ('default', '', False), ('kinsoku-off', '<w:kinsoku w:val="0"/>', False),
            ('split-run', '', True),
        )
    }


if __name__ == '__main__':
    fixture_cases = (
        cases() | aligned_edge_cases() | aligned_overhang_cases() | long_aligned_overhang_cases()
        | wrapped_aligned_tab_cases() | wrapped_decimal_tab_cases() | unbroken_decimal_tab_cases()
        | narrow_latin_bracket_cases()
    )
    for mode in MODES:
        for name, (widths, body) in fixture_cases.items():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode,
                       section_properties=section(widths))
