"""Generate Windows Word border boxes with paragraph keep options."""
from itertools import product

from generate_windows_patterned_box_cases import FIXTURES, PREFIX
from generate_windows_paragraph_border_property_cases import generate_variants, update_edge


def unmarked_dotted_keep_variants():
    for width, flow in product((8, 16), ('page', 'column')):
        seed = f'{PREFIX}pattern-group-dotted-full-size{width}-automatic-{flow}-keep-next'
        yield seed, f'{PREFIX}dotted-size{width}-keep-next-unmarked-{flow}', None


def generate_unmarked_dotted_keeps(output, fixtures=FIXTURES):
    def change(box, index, _):
        return update_edge(box, 'between', lambda edge: '')

    yield from generate_variants(output, fixtures, unmarked_dotted_keep_variants, change)


if __name__ == '__main__':
    for fixture in generate_unmarked_dotted_keeps(FIXTURES):
        print(fixture)

