"""Generate Windows Word tab leaders with varying faces, sizes and fields."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import LINE, NO_WIDOW, section

PREFIX = 'tab-leader-variants-'
FRAME = section((6000,))
TALL_FRAME = FRAME.replace('w:h="3880"', 'w:h="7480"')


def position_tab(alignment, leader):
    return f'<w:ptab w:alignment="{alignment}" w:relativeTo="margin" w:leader="{leader}"/>'


def tab_run(control, properties=''):
    return f'<w:r><w:rPr>{properties}</w:rPr>{control}</w:r>'


def cases():
    for alignment in ('right', 'center'):
        for leader in ('dot', 'hyphen', 'underscore', 'middleDot'):
            paragraphs = []
            for size, face, indent in (
                (17, '', 0),
                (22, '<w:i/>', 0),
                (28, '<w:b/>', 90),
                (35, '', 350),
                (42, '<w:b/><w:i/>', 0),
            ):
                props = f'<w:sz w:val="{size}"/>' + face
                tab = tab_run(position_tab(alignment, leader), props)
                contents = edge.run('TAG', props) + tab + edge.run('Field', props)
                paragraph = (
                    NO_WIDOW + '<w:spacing w:line="640" w:lineRule="exact"/>'
                    + f'<w:ind w:left="{indent}"/>'
                )
                paragraphs.append(edge.para(contents, paragraph))
            yield f'sizes-{alignment}-{leader.lower()}', ''.join(paragraphs), TALL_FRAME

    left = '<w:tab/>'
    authored = (
        '<w:tabs><w:tab w:val="left" w:pos="1900" w:leader="dot"/>'
        '<w:tab w:val="right" w:pos="5100" w:leader="underscore"/></w:tabs>'
    )
    paragraphs = []
    for title, middle, end in (
        ('Title', 'Middle', 'End'),
        ('Section', 'Chapter', '32'),
        ('', 'A', '42'),
    ):
        contents = edge.run(title) + tab_run(left) + edge.run(middle) + tab_run(left) + edge.run(end)
        paragraphs.append(edge.para(contents, NO_WIDOW + LINE + authored))
    yield 'two-authored', ''.join(paragraphs), FRAME


if __name__ == '__main__':
    for mode in MODES:
        for name, body, frame in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode, section_properties=frame)
