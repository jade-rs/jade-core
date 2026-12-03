"""Generate Windows Word controls spanning the headerless WMF reference-window boundary."""

from generate_windows_emf_frame_cases import ROOT, generate
from generate_windows_wmf_frame_cases import metafile

PREFIX = 'word-windows-edge-wmf-reference-'


def cases():
    for axis in ('width', 'height'):
        for boundary in (20, 21, 22):
            window = (boundary, 60) if axis == 'width' else (60, boundary)
            extent = (60, 54) if axis == 'width' else (54, 60)
            name = f'{axis}-{boundary}'
            yield name, extent, 'wmf', metafile(*window, 128, 'rectangle')[22:]


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures', picture_cases=cases, prefix=PREFIX):
        print(name)
