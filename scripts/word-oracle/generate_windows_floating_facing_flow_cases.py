"""Generate floating tables that continue or repeat across facing pages."""

from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES
from generate_windows_script_cases import write


def floating_facing_flow_variants():
    for mode, start, alignment, flow in product(
        (14, 15), (1, 2), ('inside', 'outside'), ('natural-only', 'margin-natural-then-explicit'),
    ):
        name = f'word-windows-edge-floating-facing-continuation-{flow}-{alignment}-start{start}-compat{mode}'
        yield name, mode, start, alignment, flow


def floating_facing_edge_variants():
    for alignment, edge in product(('inside', 'outside'), ('left', 'right')):
        seed = f'word-windows-edge-floating-facing-margin-{alignment}-start2-mirror1-compat15'
        yield f'{seed}-no-{edge}-rule', seed, edge


def generate_floating_facing_flow(output, fixtures=FIXTURES):
    for name, mode, start, alignment, flow in floating_facing_flow_variants():
        seed = f'word-windows-edge-floating-table-continuation-{flow}-compat{mode}'
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        xml, count = re.subn(
            r'(<w:tblpPr [^>]*?)\bw:tblpX(?:Spec)?="[^"]+"',
            rf'\g<1>w:tblpXSpec="{alignment}"', xml,
        )
        if count != 1:
            raise ValueError(f'Expected one floating table in {seed}')
        xml = re.sub(r'(<w:pgMar[^>]*/>)', rf'\g<1><w:pgNumType w:start="{start}"/>', xml)
        parts['word/document.xml'] = xml.replace('w:horzAnchor="text"', 'w:horzAnchor="margin"').encode()
        write(output / f'{name}.docx', parts)
        yield name

    yield from generate_floating_facing_edges(output, fixtures)


def generate_floating_facing_edges(output, fixtures=FIXTURES):
    for name, seed, edge in floating_facing_edge_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {key: archive.read(key) for key in archive.namelist()}
        pattern = rb'<w:' + edge.encode() + rb' w:val="single" w:sz="4" w:color="000000"/>'
        replacement = b'<w:' + edge.encode() + b' w:val="nil"/>'
        parts['word/document.xml'], count = re.subn(pattern, replacement, parts['word/document.xml'])
        if count != 4:
            raise ValueError(f'Expected one {edge} rule per page in {seed}')
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for name in generate_floating_facing_flow(FIXTURES):
        print(name)
