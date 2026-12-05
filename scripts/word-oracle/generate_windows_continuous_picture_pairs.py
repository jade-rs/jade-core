
from itertools import product
import re

from generate_windows_fixed_float_flow_cases import DRAWING_RUN, PARAGRAPH
from generate_windows_fixed_column_section_cases import PREFIX
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write


def variants():
    for placement, order, position, widths in product(
        ('same-anchor', 'earlier-paragraph'), ('low-first', 'high-first'), (0, 1), ('equal', 'unequal')
    ):
        name=f'word-windows-continuous-two-pictures-{placement}-{order}-anchor{position}-{widths}'
        seed=PREFIX+f'single-column-relative-anchor{position}-continuous-{widths}'
        yield name,seed,placement,order


def generate(output, cases=variants, fixtures=FIXTURES):
    for name, seed, placement, order in cases():
        parts=read_seed(fixtures,seed)
        text=parts['word/document.xml'].decode()
        original=re.search(DRAWING_RUN,text)
        _,opening,*_=re.finditer(PARAGRAPH,text)
        first_y,second_y=(186,72) if order=='low-first' else (72,186)
        first=set_offset('V','page',first_y,original[0])
        first=set_offset('H','page',103,first)
        count=first.count('id="921"')
        assert count==2,name
        first=first.replace('id="921"','id="922"').replace('relativeHeight="251659264"','relativeHeight="251659263"')
        second=set_offset('V','page',second_y,original[0])
        if placement=='same-anchor':
            text=text[:original.start()]+first+second+text[original.end():]
        else:
            at=text.index('</w:pPr>',opening.start())+len('</w:pPr>')
            text=text[:at]+first+text[at:original.start()]+second+text[original.end():]
        parts['word/document.xml']=text.encode()
        write(output/f'{name}.docx',parts)
        yield name

def same_anchor_variants():
    yield from (case for case in variants() if case[2] == 'same-anchor')


def generate_same_anchor_picture_pair_cases(output, fixtures=FIXTURES):
    yield from generate(output, same_anchor_variants, fixtures)


def separate_anchors_variants():
    yield from (case for case in variants() if case[2] == 'earlier-paragraph')


def generate_separate_anchors_picture_pair_cases(output, fixtures=FIXTURES):
    yield from generate(output, separate_anchors_variants, fixtures)


def chained_band_variants():
    for offset, high_first, position in product((132, 148), (True, False), (0, 1)):
        order = 'high-first' if high_first else 'low-first'
        seed = f'word-windows-continuous-two-pictures-earlier-paragraph-{order}-anchor{position}-equal'
        name = f'word-windows-continuous-picture-bands-{offset}-{order}-anchor{position}'
        yield name, seed, offset, high_first


def generate_chained_picture_band_cases(output, fixtures=FIXTURES):
    for name, seed, offset, high_first in chained_band_variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        first, second = re.finditer(DRAWING_RUN, text)
        selected = second if high_first else first
        changed = set_offset('V', 'page', offset, selected[0])
        parts['word/document.xml'] = (text[:selected.start()] + changed + text[selected.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name
