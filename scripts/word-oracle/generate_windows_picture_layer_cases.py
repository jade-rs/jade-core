"""Generate Word PDF paint-order controls for pictures overlapping text."""
from itertools import product
import re

from generate_windows_local_picture_anchor_cases import FIXTURES, text_relative_picture_seed, LABEL, DRAWING
from generate_windows_script_cases import write


def picture_layer_variants():
    for behind, x, y in product((0, 1), (60, 78), (60, 78)):
        yield f'word-windows-edge-picture-layer-behind{behind}-x{x}-y{y}', behind, x, y


def generate_picture_layers(output, fixtures=FIXTURES):
    seed,opening,section,anchor=text_relative_picture_seed(fixtures)
    for name,behind,x,y in picture_layer_variants():
        parts=seed.copy()
        picture=anchor.replace('behindDoc="0"',f'behindDoc="{behind}"')
        for axis,position in (('H',x),('V',y)):
            picture=re.sub(rf'<wp:position{axis}\b.*?</wp:position{axis}>',
                           f'<wp:position{axis} relativeFrom="page"><wp:posOffset>{position*12700}</wp:posOffset></wp:position{axis}>',picture)
        body=''.join('<w:p><w:pPr><w:spacing w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
                     + LABEL.format(f'Paint order sample line {number}')
                     + (DRAWING.format(picture) if number==2 else '') + '</w:p>'
                     for number in range(1,5))
        parts['word/document.xml']=(opening+body+section+'</w:body></w:document>').encode()
        write(output/f'{name}.docx',parts)
        yield name
