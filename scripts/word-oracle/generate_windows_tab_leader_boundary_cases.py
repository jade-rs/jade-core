"""Generate Word tab leader cases at the end of a gap."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES
from generate_windows_tab_leader_variant_cases import position_tab, tab_run
from generate_windows_unequal_column_flow_cases import LINE, NO_WIDOW, section

PREFIX = 'tab-leader-boundary-'
FRAME = section((6000,))
SWEEP_FRAME = FRAME.replace('w:h="3880"', 'w:h="10000"')


def cases():
    for leader in ('dot', 'hyphen', 'underscore', 'middleDot'):
        paragraphs = []
        for stop in range(5992, 6009):
            text = edge.run('Middle') + '<w:r><w:tab/></w:r>' + edge.run('End')
            tabs = f'<w:tabs><w:tab w:val="right" w:pos="{stop}" w:leader="{leader}"/></w:tabs>'
            paragraphs.append(edge.para(text, NO_WIDOW + LINE + tabs))
        yield leader.lower(), ''.join(paragraphs), SWEEP_FRAME

    center = tab_run(position_tab('center', 'middleDot'))
    right = tab_run(position_tab('right', 'hyphen'))
    rows = (
        ('Title', 'Middle', 'End'),
        ('Section', 'Chapter', '32'),
        ('', 'A', '42'),
    )
    body = ''.join(
        edge.para(edge.run(title) + center + edge.run(mid) + right + edge.run(end), NO_WIDOW + LINE)
        for title, mid, end in rows
    )
    yield 'positional-pair', body, FRAME

    interior_frame = FRAME.replace('w:h="3880"', 'w:h="15000"')
    fields = (('A', 3278), ('End', 3545), ('Tail', 3505), ('100', 3519),
              ('ii', 3225), ('Zebra', 3745))
    for leader in ('hyphen', 'middleDot'):
        paragraphs = []
        for field, center in fields:
            for stop in range(center - 6, center + 7):
                text = edge.run('Section') + '<w:r><w:tab/></w:r>' + edge.run(field)
                tabs = f'<w:tabs><w:tab w:val="right" w:pos="{stop}" w:leader="{leader}"/></w:tabs>'
                paragraphs.append(edge.para(text, NO_WIDOW + LINE + tabs))
        yield f'interior-{leader.lower()}', ''.join(paragraphs), interior_frame


if __name__ == '__main__':
    for mode in MODES:
        for name, body, frame in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode, section_properties=frame)
