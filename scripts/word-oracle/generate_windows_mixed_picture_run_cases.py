import re
from itertools import product

from generate_windows_fixed_float_flow_cases import DRAWING_RUN
from generate_windows_local_picture_anchor_cases import FIXTURES, read_seed
from generate_windows_picture_stack_cases import set_offset
from generate_windows_script_cases import write

def variants():
    for (first, last), form in product(
        (('modern','modern'), ('modern','vml'), ('vml','modern'), ('vml','vml'),
         ('alternate','modern'), ('modern','alternate'), ('alternate','alternate')),
        ('separate','shared')
    ):
        yield f'word-windows-mixed-picture-run-{first}-{last}-{form}', first, last, form

def mixed_picture_run_controls():
    return (case for case in variants() if case[-1] == 'separate' or 'vml' not in case[1:3])


def mixed_picture_run_vml_variants():
    return (case for case in variants() if case[-1] == 'shared' and 'vml' in case[1:3])


def legacy(index, left, top, relation):
    return (
        f'<w:pict><v:shapetype id="_x0000_t{75+index}" coordsize="21600,21600" o:spt="75" '
        'path="m,l,21600r21600,l21600,xe" filled="f" stroked="f"/>'
        f'<v:shape id="Legacy picture {index}" o:spid="_x0000_s{1060+index}" type="#_x0000_t{75+index}" '
        f'style="position:absolute;margin-left:{left}pt;margin-top:{top}pt;width:42pt;height:42pt;'
        f'z-index:{251659264+index};mso-position-horizontal-relative:page;'
        'mso-position-vertical-relative:page" stroked="f">'
        f'<v:imagedata r:id="{relation}" o:title="Legacy"/><w10:wrap type="none"/>'
        '</v:shape></w:pict>'
    )

def object_xml(kind, picture, index, left, top):
    picture = set_offset('H', 'page', left, picture)
    picture = set_offset('V', 'page', top, picture)
    picture = picture.removeprefix('<w:r>').removesuffix('</w:r>')
    if kind == 'modern':
        return picture
    relation = re.search(r'r:embed="([^"]+)"', picture)[1]
    fallback = legacy(index, left, top, relation)
    if kind == 'vml':
        return fallback
    return ('<mc:AlternateContent><mc:Choice Requires="wp14">' + picture
            + '</mc:Choice><mc:Fallback>' + fallback + '</mc:Fallback></mc:AlternateContent>')

def generate(output, cases, fixtures=FIXTURES):
    seed = 'word-windows-edge-picture-overlap-none-fixed-first-page-flags11'
    for name, kind_first, kind_last, form in cases:
        parts = read_seed(fixtures, seed)
        xml = parts['word/document.xml'].decode()
        pictures = list(re.finditer(DRAWING_RUN, xml))
        assert len(pictures) == 2 and pictures[0].end() == pictures[1].start(), name
        before = '<w:t xml:space="preserve"> Opening </w:t>'
        between = '<w:t xml:space="preserve"> With pictures </w:t>'
        after = '<w:t xml:space="preserve"> Closing </w:t>'
        first = object_xml(kind_first, pictures[0][0], 1, 117, 130)
        last = object_xml(kind_last, pictures[1][0], 2, 230, 145)
        if form == 'shared':
            content = '<w:r>' + before + first + between + last + after + '</w:r>'
        else:
            content = ''.join('<w:r>' + child + '</w:r>' for child in (before, first, between, last, after))
        parts['word/document.xml'] = (xml[:pictures[0].start()] + content + xml[pictures[1].end():]).encode()
        write(output / (name + '.docx'), parts)
        yield name
