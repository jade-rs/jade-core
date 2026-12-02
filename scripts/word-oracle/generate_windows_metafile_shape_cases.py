"""Build controls for headerless WMF and rounded metafile outlines."""

from generate_windows_emf_frame_cases import ROOT, generate, metafile as emf_picture
from generate_windows_wmf_frame_cases import SHAPES, metafile as wmf_picture

PREFIX = 'word-windows-edge-metafile-shapes-'


def cases():
    for name, (width, height), extent in (
        ('small', (12, 19), (120, 72)),
        ('wide', (200, 60), (90, 126)),
        ('large', (720, 1440), (150, 70)),
    ):
        for shape in SHAPES:
            yield (f'wmf-headerless-{name}-{shape}', extent, 'wmf',
                   wmf_picture(width, height, 128, shape)[22:])
    for name, (width, height, units), extent in (
        ('physical', (1440, 720, 96), (90, 126)),
        ('default-units', (3600, 7200, 60000), (75, 35)),
        ('logical-window', (144, 72, 60000), (120, 72)),
    ):
        yield (f'wmf-round-rectangle-{name}', extent, 'wmf',
               wmf_picture(width, height, units, 'round-rectangle'))
    for name, frame, extent, corner in (
        ('standard', (0, 0, 2646, 1588), (120, 72), (16, 14)),
        ('stretched', (0, 0, 2646, 1588), (180, 60), (38, 18)),
        ('offset', (-260, -340, 2386, 1248), (80, 110), (28, 24)),
        ('equal', (0, 0, 2646, 1588), (180, 60), (34, 27)),
        ('zero', (0, 0, 2646, 1588), (180, 60), (0, 14)),
        ('too-wide', (0, 0, 2646, 1588), (180, 60), (80, 20)),
    ):
        yield (f'emf-round-rectangle-{name}', extent, 'emf',
               emf_picture(frame, (290000, 188000), corner=corner))


if __name__ == '__main__':
    for name in generate(ROOT / 'public/fixtures', picture_cases=cases, prefix=PREFIX):
        print(name)

