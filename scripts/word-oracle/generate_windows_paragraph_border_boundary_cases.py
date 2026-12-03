"""Generate adjacent Word paragraph boxes with different border properties."""
from itertools import product
import re
from zipfile import ZipFile

from generate_windows_patterned_box_cases import FIXTURES, PATTERNS, PREFIX
from generate_windows_script_cases import write


def changed_box_variants():
    for pattern, width, mode in product(PATTERNS, (8, 16), ('top-colour', 'right-width')):
        seed = f'{PREFIX}pattern-group-{pattern.lower()}-full-size{width}'
        yield seed, f'{seed}-changed-{mode}', mode


def invisible_rule_variants():
    for pattern, width, mode in product(('dashed', 'dotted'), (8, 16), ('between-nil', 'between-none', 'bar-none')):
        seed = f'{PREFIX}pattern-group-{pattern}-size{width}-unmarked-groups'
        yield seed, f'{seed}-{mode}', mode


def generate_changed_boxes(output, fixtures=FIXTURES):
    for seed, name, mode in changed_box_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()

        def change(match):
            before, box, after = match.groups()
            if mode == 'top-colour':
                box, count = re.subn(r'(<w:top [^>]*w:color=)"4F81BD"', lambda m: m[1] + '"C0504D"', box)
            else:
                box, count = re.subn(r'(<w:right [^>]*w:sz=)"(8|16)"',
                                     lambda m: m[1] + ('"16"' if m[2] == '8' else '"8"'), box)
            if count != 1:
                raise ValueError(f'Expected to change exactly one border in {seed}')
            return before + box + after

        xml, count = re.subn(
            r'(<w:p><w:pPr>)(<w:pBdr>(?:(?!</w:pBdr>).)*</w:pBdr>)((?:(?!</w:p>).)*<w:t>Second paragraph</w:t>)',
            change, xml,
        )
        if count != 1:
            raise ValueError(f'Expected the second bordered paragraph in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def generate_invisible_rules(output, fixtures=FIXTURES):
    for seed, name, mode in invisible_rule_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()
        edge, value = mode.split('-', 1)
        xml, count = re.subn(
            r'(</w:pBdr>)(?=(?:(?!</w:p>).)*<w:t>Second paragraph</w:t>)',
            lambda match: f'<w:{edge} w:val="{value}"/>' + match[1], xml,
        )
        if count != 1:
            raise ValueError(f'Expected the second bordered paragraph in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


def omitted_space_variants():
    for pattern, width in product(('dashed', 'dotted'), (8, 16)):
        seed = f'{PREFIX}pattern-group-{pattern}-size{width}-unmarked-groups'
        yield seed, f'{seed}-omitted-zero-top-space', 'omitted-space'


def generate_omitted_space(output, fixtures=FIXTURES):
    for seed, name, _ in omitted_space_variants():
        with ZipFile(fixtures / f'{seed}.docx') as archive:
            parts = {member: archive.read(member) for member in archive.namelist()}
        xml = parts['word/document.xml'].decode()

        def change(match):
            before, box, after = match.groups()
            space = '' if '<w:t>Second paragraph</w:t>' in after else ' w:space="0"'
            box, count = re.subn(r'(<w:top [^>]*?) w:space="4"', lambda top: top[1] + space, box)
            if count != 1:
                raise ValueError(f'Expected one spaced top edge per paragraph in {seed}')
            return before + box + after

        xml, count = re.subn(
            r'(<w:pBdr>)((?:(?!</w:pBdr>).)*)(</w:pBdr>(?:(?!</w:p>).)*)',
            change, xml,
        )
        if count != 3:
            raise ValueError(f'Expected three bordered paragraphs in {seed}')
        parts['word/document.xml'] = xml.encode()
        write(output / f'{name}.docx', parts)
        yield name


if __name__ == '__main__':
    for fixture in generate_changed_boxes(FIXTURES):
        print(fixture)

    for fixture in generate_invisible_rules(FIXTURES):
        print(fixture)
    for fixture in generate_omitted_space(FIXTURES):
        print(fixture)
