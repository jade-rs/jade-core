"""Generate Windows Word cases for tabs that flow through equal-width columns."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES, text_run
from generate_windows_unequal_column_flow_cases import LINE, LINE_BREAK, NO_WIDOW, section

PREFIX = 'equal-column-tabs-'


def equal_section(count, explicit):
    width = (6000 - 400 * (count - 1)) // count
    original = section((width,) * count)
    if explicit:
        return original
    return original.split('<w:cols ', 1)[0] + f'<w:cols w:num="{count}" w:space="400"/>'


def tabbed_run(control, field, properties=''):
    return ''.join(
        edge.run(f'Lead{index:02} ') + f'<w:r>{control}</w:r>' + edge.run(field, properties)
        for index in range(18)
    )


def cases():
    phrase = 'Field value before another part '
    number = '12345.67 and another value '
    stops = (
        ('authored-right', 2, False, 'right', 2480, phrase),
        ('authored-center', 2, True, 'center', 1860, phrase),
        ('authored-decimal', 3, False, 'decimal', 1280, number),
    )
    results = {}
    for name, columns, explicit, kind, position, field in stops:
        properties = (NO_WIDOW + LINE
                      + f'<w:tabs><w:tab w:val="{kind}" w:pos="{position}"/></w:tabs>')
        text = tabbed_run('<w:tab/>', field)
        results[name] = (equal_section(columns, explicit), edge.para(text, properties))
    for alignment, relative, explicit, indent in (
        ('right', 'margin', True, ''),
        ('center', 'margin', False, ''),
        ('right', 'indent', False, '<w:ind w:left="260" w:right="340"/>'),
    ):
        control = f'<w:ptab w:relativeTo="{relative}" w:alignment="{alignment}" w:leader="none"/>'
        text = tabbed_run(control, phrase, '<w:b/><w:sz w:val="28"/>')
        results[f'positional-{alignment}-{relative}'] = (
            equal_section(2, explicit),
            edge.para(text, NO_WIDOW + LINE + indent),
        )
    heading = edge.para(text_run('HEAD ONE', LINE_BREAK, 'HEAD TWO'), NO_WIDOW + LINE)
    tail = edge.para(edge.run('TAIL'), NO_WIDOW + LINE)
    return {name: (columns, heading + body + tail) for name, (columns, body) in results.items()}


if __name__ == '__main__':
    for mode in MODES:
        for name, (section_properties, body) in cases().items():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode,
                       section_properties=section_properties)
