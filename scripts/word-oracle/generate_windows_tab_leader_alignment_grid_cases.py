"""Generate Word tab leader cases near printer-dot boundaries."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import LINE, NO_WIDOW, section

PREFIX = 'tab-leader-alignment-grid-'
FRAME = section((6000,)).replace('w:h="3880"', 'w:h="15000"')


def cases():
    fields_by_alignment = (
        ('left', ('A', 'End', '100')),
        ('center', ('A', 'End', '100')),
        ('decimal', ('A', '12.34', '100')),
    )
    for alignment, fields in fields_by_alignment:
        for leader in ('dot', 'hyphen', 'underscore', 'middleDot'):
            paragraphs = []
            for field in fields:
                text = edge.run('Section') + '<w:r><w:tab/></w:r>' + edge.run(field)
                for stop in range(3500, 3521):
                    tabs = (f'<w:tabs><w:tab w:val="{alignment}" w:pos="{stop}" '
                            f'w:leader="{leader}"/></w:tabs>')
                    paragraphs.append(edge.para(text, NO_WIDOW + LINE + tabs))
            yield f'{alignment}-{leader.lower()}', ''.join(paragraphs), FRAME


if __name__ == '__main__':
    for mode in MODES:
        for name, body, frame in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode, section_properties=frame)
