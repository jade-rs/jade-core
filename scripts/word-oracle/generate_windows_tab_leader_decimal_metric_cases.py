"""Generate Windows Word numeric fields paired at left and decimal stops."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES
from generate_windows_tab_leader_decimal_grid_cases import FRAME, SIZES
from generate_windows_unequal_column_flow_cases import LINE, NO_WIDOW

PREFIX = 'tab-leader-decimal-metrics-'


def cases():
    for size in SIZES:
        props = f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
        paragraphs = []
        for count in range(1, 13):
            for digits, suffix in (
                ('123456789012'[:count], '.4'),
                ('8' * count, ' / rate'),
                ('908172635490'[:count], '.56'),
            ):
                text = edge.run('Section') + '<w:r><w:tab/></w:r>' + edge.run(digits + suffix, props)
                for alignment in ('left', 'decimal'):
                    tabs = f'<w:tabs><w:tab w:val="{alignment}" w:pos="4500"/></w:tabs>'
                    paragraphs.append(edge.para(text, NO_WIDOW + LINE + tabs))
        yield str(size), ''.join(paragraphs), FRAME


if __name__ == '__main__':
    for mode in MODES:
        for name, body, frame in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode, section_properties=frame)
