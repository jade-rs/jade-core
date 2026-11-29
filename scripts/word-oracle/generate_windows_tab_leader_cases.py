"""Build Windows Word probes for aligned tab leaders."""
import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import LINE, LINE_BREAK, NO_WIDOW, section

PREFIX = 'aligned-tab-leader-'
FRAME = section((6000,))
FIELDS = (
    ('TAG', 'Field', ''),
    ('Chapter', '123.45', ''),
    ('Introduction', 'Summary note', ''),
    ('TAG', 'Field value before another part', ''),
    ('Part', 'Section', '<w:b/>'),
)
LEADERS = ('dot', 'hyphen', 'underscore', 'middleDot')


def cases():
    for kind in ('right', 'center', 'position-right', 'position-center'):
        for leader in LEADERS:
            paragraphs = []
            for prefix, field, props in FIELDS:
                controls = NO_WIDOW + LINE
                if kind.startswith('position-'):
                    alignment = kind.removeprefix('position-')
                    tab = f'<w:ptab w:alignment="{alignment}" w:relativeTo="margin" w:leader="{leader}"/>'
                else:
                    position = 3020 if kind == 'center' else 4020
                    controls += f'<w:tabs><w:tab w:val="{kind}" w:pos="{position}" w:leader="{leader}"/></w:tabs>'
                    tab = '<w:tab/>'
                tab_run = f'<w:r><w:rPr>{props}</w:rPr>{tab}</w:r>'
                paragraphs.append(edge.para(edge.run(prefix, props) + tab_run + edge.run(field, props), controls))
            yield f'{kind}-{leader.lower()}', ''.join(paragraphs)


if __name__ == '__main__':
    for mode in MODES:
        for name, body in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode, section_properties=FRAME)
