"""Generate the Windows Word fixtures with aligned tabs at line start."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES, text_run
from generate_windows_unequal_column_flow_cases import LINE, LINE_BREAK, NO_WIDOW, section

PREFIX = 'leading-aligned-tab-'
SAMPLES = (
    'Field value before another part',
    'ABCDEFGHIJKLMNOPQRST AV',
    '12345.67 and another number',
    '123456789012345678901234 words',
    'Field',
)


def cases():
    for kind, width, positional in (
        ('center', 2800, False),
        ('center', 1800, True),
        ('right', 2240, True),
    ):
        options = NO_WIDOW + LINE
        suffix = f'{kind}-{width}'
        if positional:
            suffix = f'positional-{suffix}'
            tab = f'<w:ptab w:relativeTo="margin" w:alignment="{kind}" w:leader="none"/>'
        else:
            tab = '<w:tab/>'
            position = width * 78 // 100
            options += f'<w:tabs><w:tab w:val="{kind}" w:pos="{position}"/></w:tabs>'
        body = ''.join(edge.para(text_run(tab, sample), options) for sample in SAMPLES)
        body += edge.para(text_run('Compare a hard line break', LINE_BREAK, tab, SAMPLES[0]), options)
        section_properties = section((width,)).replace('w:w="8000"', f'w:w="{width + 2000}"', 1)
        yield suffix, section_properties, body


if __name__ == '__main__':
    for mode in MODES:
        for name, section_properties, body in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode,
                       section_properties=section_properties)
