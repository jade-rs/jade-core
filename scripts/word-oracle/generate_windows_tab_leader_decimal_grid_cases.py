"""Generate Windows Word numeric decimal anchors on tab leader boundaries."""

import generate_windows_edge_cases as edge
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import LINE, NO_WIDOW, section

PREFIX = 'tab-leader-decimal-grid-'
FRAME = (section((10000,)).replace('w:w="8000"', 'w:w="12000"')
         .replace('w:h="3880"', 'w:h="15000"'))
SIZES = (17, 20, 22, 24, 28, 35, 42)


def cases():
    for leader, pitch in (('dot', 28), ('hyphen', 33), ('underscore', 56), ('middleDot', 33)):
        paragraphs = []
        for size in SIZES:
            props = f'<w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
            for count in range(1, 13):
                prefix = ('123456789012', '888888888888', '908172635490')[count % 3][:count]
                suffix = ('.4', '.56', ' / rate')[count % 3]
                text = edge.run('Section') + '<w:r><w:tab/></w:r>' + edge.run(prefix + suffix, props)
                # Choose a stop near a whole leader advance, then sample
                # both sides in twips. Arial's tabular digits are 1139/2048 em.
                advance_dots = count * 1139 / 2048 * size / 2 * 600 / 72
                end = round((2125 - advance_dots) / pitch) * pitch
                center = round((end + advance_dots - 417) * 2.4)
                for stop in range(center - 4, center + 5):
                    tabs = (f'<w:tabs><w:tab w:val="decimal" w:pos="{stop}" '
                            f'w:leader="{leader}"/></w:tabs>')
                    paragraphs.append(edge.para(text, NO_WIDOW + LINE + tabs))
        yield leader.lower(), ''.join(paragraphs), FRAME


if __name__ == '__main__':
    for mode in MODES:
        for name, body, frame in cases():
            edge.write(f'{PREFIX}{name}-compat{mode}', body, mode, section_properties=frame)
