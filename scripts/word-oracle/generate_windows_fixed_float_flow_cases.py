from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

DRAWING_RUN=r'<w:r><w:drawing><wp:anchor\b.*?</wp:anchor></w:drawing></w:r>'
PARAGRAPH=r'<w:p\b[^>]*>.*?</w:p>'


def fixed_picture_hard_page_variants():
    for boundary, mode in product(('page-before','page-leading','page-trailing'),(14,15)):
        yield f'word-windows-edge-fixed-top-bottom-flow-{boundary}-compat{mode}',boundary,mode


def fixed_picture_column_variants():
    for boundary, mode in product(('column-same','column-leading','column-trailing'),(14,15)):
        yield f'word-windows-edge-fixed-top-bottom-flow-{boundary}-compat{mode}',boundary,mode


def fixed_picture_page_fit_variants():
    for boundary, mode in product(('page-fit','page-advance'),(14,15)):
        yield f'word-windows-edge-fixed-top-bottom-flow-{boundary}-compat{mode}',boundary,mode


def generate_fixed_picture_flow_cases(output, variants, fixtures=FIXTURES):
    for name,boundary,mode in variants():
        seed=f'word-windows-edge-fixed-top-bottom-lookahead-picture-y72-compat{mode}'
        parts=read_seed(fixtures,seed)
        text=parts['word/document.xml'].decode()
        first,second=re.finditer(DRAWING_RUN,text)
        text=text[:second.start()]+text[second.end():]
        if boundary in ('page-fit','page-advance'):
            height=3348 if boundary=='page-fit' else 3148
            text=text.replace('w:h="15840"',f'w:h="{height}"',1)
            shortened=first[0].replace('cy="533400"','cy="152400"')
            assert shortened!=first[0],name
            text=text[:first.start()]+shortened+text[first.end():]
        if boundary.startswith('column-'):
            text=text.replace('<w:cols w:space="720"/>','<w:cols w:num="2" w:space="720"/>',1)
        if boundary=='page-before':
            _,paragraph,*_=re.finditer(PARAGRAPH,text)
            changed=paragraph[0].replace('<w:spacing','<w:pageBreakBefore/><w:spacing',1)
            assert changed!=paragraph[0],name
            text=text[:paragraph.start()]+changed+text[paragraph.end():]
        elif boundary.endswith(('-leading','-trailing')):
            kind,where=boundary.split('-')
            paragraphs=list(re.finditer(PARAGRAPH,text))
            paragraph=paragraphs[1 if where=='leading' else 0]
            at=(text.index('</w:pPr>',paragraph.start())+len('</w:pPr>') if where=='leading'
                else paragraph.end()-len('</w:p>'))
            text=text[:at]+f'<w:r><w:br w:type="{kind}"/></w:r>'+text[at:]
        parts['word/document.xml']=text.encode()
        write(output/f'{name}.docx',parts)
        yield name


def fixed_picture_flow_control_variants():
    for case in fixed_picture_hard_page_variants():
        if case[1] != 'page-leading':
            yield case
    for case in fixed_picture_column_variants():
        if case[1] == 'column-same':
            yield case


def fixed_picture_explicit_flow_variants():
    for case in fixed_picture_hard_page_variants():
        if case[1] == 'page-leading':
            yield case
    for case in fixed_picture_column_variants():
        if case[1] != 'column-same':
            yield case


def fixed_picture_column_span_variants():
    for timing, (ending, x) in product(('column-leading', 'column-trailing'), (('other-column', 375), ('gutter', 280))):
        seed = f'word-windows-edge-fixed-top-bottom-flow-{timing}-compat15'
        yield seed + '-' + ending, seed, x


def generate_fixed_picture_explicit_flow_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_flow_cases(output, fixed_picture_explicit_flow_variants, fixtures)
    for name, seed, x in fixed_picture_column_span_variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        anchor = re.search(DRAWING_RUN, text)
        assert anchor is not None, name
        changed = set_offset('H', 'page', x, anchor[0])
        parts['word/document.xml'] = (text[:anchor.start()] + changed + text[anchor.end():]).encode()
        write(output / f'{name}.docx', parts)
        yield name


def fixed_picture_page_height_variants():
    for height, preceding in product((160, 168, 184, 210), ('previous', 'first')):
        yield f'word-windows-edge-fixed-top-bottom-flow-h{height}-{preceding}', height, preceding


def generate_fixed_picture_automatic_flow_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_flow_cases(output, fixed_picture_page_fit_variants, fixtures)
    for name, height, preceding in fixed_picture_page_height_variants():
        parts = read_seed(fixtures, 'word-windows-edge-fixed-top-bottom-flow-page-fit-compat15')
        text = parts['word/document.xml'].decode().replace('w:h="3348"', f'w:h="{height * 20}"', 1)
        if preceding == 'first':
            first = re.search(PARAGRAPH, text)
            assert first is not None, name
            text = text[:first.start()] + text[first.end():]
        parts['word/document.xml'] = text.encode()
        write(output / f'{name}.docx', parts)
        yield name


def fixed_picture_break_anchor_order_variants():
    for boundary, mode in product(('page-leading', 'column-leading'), (14, 15)):
        seed = f'word-windows-edge-fixed-top-bottom-flow-{boundary}-compat{mode}'
        yield seed + '-anchor-before-break', seed


def generate_fixed_picture_break_anchor_order_cases(output, fixtures=FIXTURES):
    for name, seed in fixed_picture_break_anchor_order_variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        drawing = re.search(DRAWING_RUN, text)
        hard_break = re.search(r'<w:r><w:br w:type="(?:page|column)"/></w:r>', text)
        assert hard_break is not None and drawing is not None and hard_break.end() < drawing.start(), name
        parts['word/document.xml'] = (
            text[:hard_break.start()] + drawing[0] + text[hard_break.start():drawing.start()] + text[drawing.end():]
        ).encode()
        write(output / f'{name}.docx', parts)
        yield name


def fixed_picture_combined_break_run_variants():
    for kind, mode, position in product(('page', 'column'), (14, 15), (0, 1)):
        seed = f'word-windows-edge-fixed-top-bottom-flow-{kind}-leading-compat{mode}'
        order = ('before', 'after')[position]
        yield f'{seed}-same-run-{order}-break', seed, 1, position, True


def fixed_picture_consecutive_page_break_variants():
    for mode, position in product((14, 15), range(3)):
        seed = f'word-windows-edge-fixed-top-bottom-flow-page-leading-compat{mode}'
        yield f'{seed}-double-break-drawing-position{position}', seed, 2, position, False


def generate_fixed_picture_break_sequences(output, variants, fixtures):
    for name, seed, break_count, position, combine_run in variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        drawing = re.search(DRAWING_RUN, text)
        hard_break = re.search(r'<w:r><w:br w:type="(?:page|column)"/></w:r>', text)
        assert hard_break is not None and drawing is not None and hard_break.end() < drawing.start(), name
        drawing_run, break_run = drawing[0], hard_break[0]
        if combine_run:
            drawing_run = drawing_run.removeprefix('<w:r>').removesuffix('</w:r>')
            break_run = break_run.removeprefix('<w:r>').removesuffix('</w:r>')
        sequence = break_run * position + drawing_run + break_run * (break_count - position)
        if combine_run:
            sequence = '<w:r>' + sequence + '</w:r>'
        parts['word/document.xml'] = (
            text[:hard_break.start()] + sequence + text[hard_break.end():drawing.start()] + text[drawing.end():]
        ).encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_fixed_picture_combined_break_run_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_break_sequences(output, fixed_picture_combined_break_run_variants, fixtures)


def generate_fixed_picture_consecutive_page_break_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_break_sequences(output, fixed_picture_consecutive_page_break_variants, fixtures)


def fixed_picture_page_then_column_variants():
    for position, mode in product(range(3), (14, 15)):
        seed = f'word-windows-edge-fixed-top-bottom-flow-column-leading-compat{mode}'
        yield f'{seed}-page-column-anchor{position}', seed, ('page', 'column'), position


def generate_fixed_picture_leading_flow_cases(
    output, variants, fixtures, *, start_in_last_column=False, combine_run=False,
    columns=2, horizontal_column_offset=None,
):
    for name, seed, sequence, position in variants():
        parts = read_seed(fixtures, seed)
        text = parts['word/document.xml'].decode()
        drawing = re.search(DRAWING_RUN, text)
        hard_break = re.search(r'<w:r><w:br w:type="column"/></w:r>', text)
        assert hard_break is not None and drawing is not None and hard_break.end() < drawing.start(), name
        drawing_run = drawing[0]
        if horizontal_column_offset is not None:
            drawing_run = set_offset('H', 'column', horizontal_column_offset, drawing_run)
        runs = [f'<w:r><w:br w:type="{kind}"/></w:r>' for kind in sequence]
        runs.insert(position, drawing_run)
        run_xml = ''.join(runs)
        if combine_run:
            run_xml = '<w:r>' + ''.join(run.removeprefix('<w:r>').removesuffix('</w:r>') for run in runs) + '</w:r>'
        text = text[:hard_break.start()] + run_xml + text[hard_break.end():drawing.start()] + text[drawing.end():]
        if columns != 2:
            assert 'w:num="2"' in text, name
            text = text.replace('w:num="2"', f'w:num="{columns}"', 1)
        if start_in_last_column:
            first = re.search(PARAGRAPH, text)
            assert first is not None, name
            at = text.index('</w:pPr>', first.start()) + len('</w:pPr>')
            text = text[:at] + '<w:r><w:br w:type="column"/></w:r>' + text[at:]
        parts['word/document.xml'] = text.encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_fixed_picture_page_then_column_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_leading_flow_cases(output, fixed_picture_page_then_column_variants, fixtures)


def fixed_picture_column_page_flow_variants():
    for sequence, position, mode in product(
        (('column', 'page'), ('column', 'column')), range(3), (14, 15),
    ):
        seed = f'word-windows-edge-fixed-top-bottom-flow-column-leading-compat{mode}'
        yield f'{seed}-{sequence[0]}-{sequence[1]}-anchor{position}', seed, sequence, position


def fixed_picture_last_column_break_variants():
    for position, mode in product(range(2), (14, 15)):
        seed = f'word-windows-edge-fixed-top-bottom-flow-column-leading-compat{mode}'
        yield f'{seed}-last-column-anchor{position}', seed, ('column',), position


def generate_fixed_picture_column_page_flow_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_leading_flow_cases(output, fixed_picture_column_page_flow_variants, fixtures)
    yield from generate_fixed_picture_leading_flow_cases(
        output, fixed_picture_last_column_break_variants, fixtures, start_in_last_column=True,
    )


def fixed_picture_same_run_column_flow_variants():
    seed = 'word-windows-edge-fixed-top-bottom-flow-column-leading-compat15'
    for kind, position in product(('page', 'column'), range(3)):
        yield f'{seed}-{kind}-same-run-anchor{position}', seed, ('column', kind), position


def fixed_picture_three_column_flow_variants():
    seed = 'word-windows-edge-fixed-top-bottom-flow-column-leading-compat15'
    for position in range(4):
        yield f'{seed}-three-column-anchor{position}', seed, ('column',) * 3, position


def fixed_picture_column_relative_flow_variants(mode=15):
    seed = f'word-windows-edge-fixed-top-bottom-flow-column-leading-compat{mode}'
    for suffix, sequence in (
        ('page-column-relative', ('column', 'page')),
        ('column-column-relative', ('column', 'column')),
        ('page-then-column-relative', ('page', 'column')),
        ('single-column-relative', ('column',)),
    ):
        for position in range(len(sequence) + 1):
            yield f'{seed}-{suffix}-anchor{position}', seed, sequence, position


def generate_fixed_picture_leading_column_control_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_leading_flow_cases(
        output, fixed_picture_same_run_column_flow_variants, fixtures, combine_run=True,
    )
    yield from generate_fixed_picture_leading_flow_cases(
        output, fixed_picture_three_column_flow_variants, fixtures, columns=3,
    )


def generate_fixed_picture_column_relative_flow_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_leading_flow_cases(
        output, fixed_picture_column_relative_flow_variants, fixtures, horizontal_column_offset=20,
    )


def fixed_picture_legacy_column_relative_flow_variants():
    positions = (
        '-page-column-relative-anchor1',
        '-column-column-relative-anchor1',
        '-page-then-column-relative-anchor2',
        '-single-column-relative-anchor1',
    )
    for case in fixed_picture_column_relative_flow_variants(mode=14):
        if case[0].endswith(positions):
            yield case


def generate_fixed_picture_legacy_column_relative_flow_cases(output, fixtures=FIXTURES):
    yield from generate_fixed_picture_leading_flow_cases(
        output, fixed_picture_legacy_column_relative_flow_variants, fixtures, horizontal_column_offset=20,
    )
