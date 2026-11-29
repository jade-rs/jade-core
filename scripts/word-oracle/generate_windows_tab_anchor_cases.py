"""Generate Windows Word fixtures for mixed and indented position tabs."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import LINE, NO_WIDOW, section

PREFIX = 'tab-anchor-'
INDENT = '<w:ind w:left="260" w:right="380"/>'


def position_tab(alignment, reference='margin'):
    return f'<w:ptab w:alignment="{alignment}" w:relativeTo="{reference}" w:leader="none"/>'


def controls(parts):
    return ''.join(
        f'<w:r>{part}</w:r>' if part.startswith('<') else edge.run(part)
        for part in parts
    )


def cases():
    authored = '<w:tab/>'
    for name, kind, position, first, second, indent in (
        ('center-then-right', 'center', 1200, authored, position_tab('right'), ''),
        ('left-then-decimal', 'decimal', 1580, position_tab('left'), authored, ''),
        ('right-then-indent-center', 'right', 1400, authored, position_tab('center', 'indent'), INDENT),
    ):
        properties = (
            NO_WIDOW + LINE
            + f'<w:tabs><w:tab w:val="{kind}" w:pos="{position}"/></w:tabs>'
            + indent
        )
        fields = (
            ('Alpha ', first, 'Mid value ', second, 'End text'),
            ('Prefix ', first, 'Field value before another part ', second, '12345.67 another value'),
            ('TAG', first, '12345.67 ', second, 'ABCDEFGHIJKLMN phrase'),
        )
        yield name, ''.join(edge.para(controls(row), properties) for row in fields)

    fields = ('Field', 'Field value before another part', 'ABCDEFGHIJKLMNOPQRST AV')
    yield 'margin-right-with-indent', ''.join(
        edge.para(controls(('Prefix ', position_tab('right'), field)), NO_WIDOW + LINE + INDENT)
        for field in fields
    )


if __name__ == '__main__':
    frame = section((2800,)).replace('w:w="8000"', 'w:w="4800"', 1)
    for mode in MODES:
        for name, body in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode, section_properties=frame)
