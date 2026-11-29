"""Generate Windows Word tab fixtures for equal-width columns."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES, text_run
from generate_windows_unequal_column_flow_cases import LINE, LINE_BREAK, NO_WIDOW, section

PREFIX = 'equal-column-tabs-'


def cases():
    columns = section((2800, 2800)).split('<w:cols ', 1)[0] + '<w:cols w:num="2" w:space="400"/>'
    field = 'Field value before another part '
    text = ''.join(
        edge.run(f'Lead{index:02} ') + '<w:r><w:tab/></w:r>' + edge.run(field)
        for index in range(18)
    )
    heading = edge.para(text_run('HEAD ONE', LINE_BREAK, 'HEAD TWO'), NO_WIDOW + LINE)
    tab = '<w:tabs><w:tab w:val="right" w:pos="2480"/></w:tabs>'
    paragraph = edge.para(text, NO_WIDOW + LINE + tab)
    tail = edge.para(edge.run('TAIL'), NO_WIDOW + LINE)
    return {'authored-right': (columns, heading + paragraph + tail)}


if __name__ == '__main__':
    for mode in MODES:
        for name, (section_properties, body) in cases().items():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode,
                       section_properties=section_properties)
