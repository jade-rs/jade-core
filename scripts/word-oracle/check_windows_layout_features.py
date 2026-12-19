"""Compare page-layout feature probes with Windows Word Print Layout.

Each capture group holds the documents that Word and the renderer lay out
identically. A group names the generator cohort that reproduces its inputs,
so a renderer fix can add a group without replacing an earlier archive.
"""

import argparse
from pathlib import Path
from tempfile import TemporaryDirectory

from check_platform_coordinates import require
from check_windows_manual_page_breaks import (
    CAPTURE_ROOT, FIXTURES, WORD_VERSION, check_capture,
)
from generate_windows_layout_feature_cases import PREFIX, cases, write


# group: (generator cohort, archive SHA-256, fixture names without the prefix)
CAPTURES = {
    'feature-page-setup': (
        'feature-page-setup',
        '0c25792087f7693992929bdfeccb961766d0f895d64290271c3ba8fc64890ef0',
        {
            'page-setup-a5',
            'page-setup-footer-tall',
            'page-setup-gutter-left',
            'page-setup-gutter-top',
            'page-setup-header-distance-large',
            'page-setup-header-footer-tall',
            'page-setup-header-tall',
            'page-setup-landscape',
            'page-setup-mirror-gutter',
            'page-setup-mirror-margins',
            'page-setup-valign-both',
            'page-setup-valign-bottom',
            'page-setup-valign-center',
            'page-setup-valign-center-two-pages',
        },
    ),
    'feature-section-breaks': (
        'feature-section-breaks',
        '3d1bdd4910edaff433b34fd37a5110dd501ab8d3ae3247be86be7ea2805c93a9',
        {
            'section-continuous-columns-balanced',
            'section-next-page-margins',
            'section-page-number-formats',
            'section-title-page',
            'section-type-evenpage',
            'section-type-evenpage-after-one-page',
            'section-type-nextpage',
            'section-type-oddpage',
            'section-type-oddpage-after-one-page',
        },
    ),
    'feature-line-numbering': (
        'feature-line-numbering',
        '94884449dfabaa7469b1b47295a8bff2eee02a51731b63805ee426e26a84966e',
        {
            'line-numbers-count-1',
            'line-numbers-count-5',
            'line-numbers-distance',
            'line-numbers-restart-continuous',
            'line-numbers-restart-page',
            'line-numbers-start-10',
            'line-numbers-suppressed',
        },
    ),
    'feature-pagination': (
        'feature-pagination',
        'c6c97098dd9d89dd02e36ed487f073f0469972cb3fd2982b1d8595bdd720c723',
        {
            'pagination-keep-lines-fit-2',
            'pagination-keep-lines-fit-4',
            'pagination-keep-next-chain',
            'pagination-keep-next-fit-1',
            'pagination-keep-next-fit-2',
            'pagination-keep-next-fit-3',
            'pagination-keep-next-longer-than-page',
            'pagination-line-atleast-bottom-1440',
            'pagination-line-atleast-bottom-1441',
            'pagination-line-atleast-bottom-1460',
            'pagination-line-auto-276',
            'pagination-line-auto-360',
            'pagination-line-auto-480',
            'pagination-line-exact-bottom-1440',
            'pagination-line-exact-bottom-1441',
            'pagination-line-exact-bottom-1460',
            'pagination-page-break-before-space',
            'pagination-space-before-after-45',
            'pagination-widow-0-fit-1',
            'pagination-widow-0-fit-2',
            'pagination-widow-0-fit-3',
            'pagination-widow-0-fit-4',
            'pagination-widow-0-fit-5',
            'pagination-widow-1-fit-1',
            'pagination-widow-1-fit-2',
            'pagination-widow-1-fit-3',
            'pagination-widow-1-fit-4',
            'pagination-widow-1-fit-5',
        },
    ),
    'feature-columns': (
        'feature-columns',
        '73e3c387ac1ab12f89f23c416f1acbeb7ccb82b5043096591fc4c30ab7267206',
        {
            'columns-column-breaks',
            'columns-three-equal',
            'columns-three-unequal',
            'columns-two-keep',
            'columns-two-separator',
        },
    ),
    'feature-frames': (
        'feature-frames',
        'e7242796989817e472e40c1f55e1b82fac2d7d4ee534899ac970eccff64c3017',
        {
            'frame-text-frame-center',
            'frame-text-frame-fixed-height',
            'frame-text-frame-left',
            'frame-text-frame-no-wrap',
            'frame-text-frame-offset',
            'frame-text-frame-page-anchored',
            'frame-text-frame-right',
        },
    ),
    'feature-hidden-text': (
        'feature-hidden-text',
        '40c0e17eeb6d4a5f8fd2408c9dd6920efbef02b7702c18f7f34fc4b68be5ce6b',
        {
            'hidden-break',
            'hidden-run',
            'hidden-tab',
            'hidden-web-hidden',
        },
    ),
    'feature-lists': (
        'feature-lists',
        '2ed6786cfc2ea349fcc0c506575c6a28027a4ee63ddeb2a7434f5828a18b7e2d',
        {
            'list-bullets',
            'list-decimal-outline',
            'list-legal',
            'list-no-restart',
            'list-roman-letter-right',
            'list-suffix-nothing',
            'list-suffix-space',
            'list-wide-labels',
        },
    ),
    'feature-characters': (
        'feature-characters',
        '48992fcc8df6525819ea6bcaa6fe2bf6b08a336ad136543729fd58dc2b8acf70',
        {
            'character-scale-150',
            'character-scale-200',
        },
    ),
    'feature-doc-grid': (
        'feature-doc-grid',
        'ae175e322659636b008f74053b6dfaaab97231c0643cf5d2705d4168a9981a5f',
        {
            'grid-fill-page-350',
            'grid-fill-page-360',
            'grid-lines-240',
            'grid-lines-312',
            'grid-lines-360',
            'grid-lines-480',
        },
    ),
    'feature-line-spacing': (
        'feature-line-spacing',
        '008d804213c57fe76a896b9f0ab0896d816d7e019c80a2f7102b1a3904f73492',
        {
            'line-spacing-auto-arial',
            'line-spacing-auto-courier',
            'line-spacing-before-after',
            'line-spacing-contextual',
        },
    ),
    'feature-header-footer': (
        'feature-header-footer',
        '5d5b4ea4467c71838c7061fa0a22eaebfe2e5ecd310d3cf34807ee9d30ca8eeb',
        {
            'header-footer-even-ignored',
            'header-footer-first-page-empty',
            'header-footer-header-large-font',
            'header-footer-header-table',
            'header-footer-odd-even',
        },
    ),
    'feature-table-pagination': (
        'feature-table-pagination',
        'cd89348ee51891c54807788164b72ce1f1a0af2f0e18df7f278021cc10b201ce',
        {
            'table-at-least-rows',
            'table-exact-rows',
            'table-header-row',
            'table-keep-next-table-0',
            'table-keep-next-table-1',
            'table-keep-next-table-2',
            'table-plain',
            'table-tall-rows-cant-split',
            'table-tall-rows-split',
            'table-two-header-rows',
        },
    ),
    'feature-break-text': (
        'feature-break-text',
        'ca2fa8be2935215511d99d502a71fe83bddd3539ccc71148f472533e8fdcb0b2',
        {
            'text-unbreakable-narrow',
        },
    ),
    'feature-indents': (
        'feature-indents',
        '02e1753b333ede78ba08bb2a628a57cd3f11d8d685f2d6de7457ba9ca7b41aef',
        {
            'indent-aligned-center',
            'indent-aligned-right',
            'indent-columns',
            'indent-mirror-indents',
            'indent-mirror-indents-margins',
            'indent-variants',
        },
    ),
    'feature-break-text-fixed-1': (
        'feature-break-text',
        '7c5c3eebc10a40bcb2e62dd776e3d1cfc9e2972356b70dc79ed4b5979ca37468',
        {
            'text-line-breaks',
        },
    ),
    'feature-columns-fixed-1': (
        'feature-columns',
        '3b7eee206b6b48e0833522e77e2f44164f1301b5846de736b40f6ce77f56194f',
        {
            'columns-two-narrow-gap',
            'columns-two-unequal',
        },
    ),
    'feature-default-tabs-fixed-1': (
        'feature-default-tabs',
        'a929d1132b34faee01dd3b71a7006905af69bf54160cd25f533b9bdb8b1c90b6',
        {
            'default-tab-stop-1134',
            'default-tab-stop-2000',
            'default-tab-stop-360',
            'default-tab-stop-720',
        },
    ),
    'feature-frames-fixed-1': (
        'feature-frames',
        '13b577b3ef641b1a2149959200cbb4d5c8f674bef3f4eafd3992689bc4c7fbc8',
        {
            'frame-drop-cap-distance',
            'frame-drop-cap-margin',
            'frame-drop-cap-three-lines',
        },
    ),
    'feature-indents-fixed-1': (
        'feature-indents',
        '652a7d3010a21eb73c676de79ae7d3dad225c63d9fc3cc5d57e521851266f83f',
        {
            'indent-aligned-both',
        },
    ),
    'feature-line-numbering-fixed-1': (
        'feature-line-numbering',
        'b54be2c2e303d00f81ffdc8e34eb534982d636c8129d30fb02a512d8d0ec5da6',
        {
            'line-numbers-sections-continuous',
            'line-numbers-sections-newsection',
            'line-numbers-two-columns',
        },
    ),
    'feature-lists-fixed-1': (
        'feature-lists',
        '966bd93c1c2ff57e125d61076b7c7a36356ed511991ed750635f92ba76b4ffec',
        {
            'list-start-values',
        },
    ),
    'feature-page-setup-fixed-1': (
        'feature-page-setup',
        '7dd5b71cd06a71079436eebf142f04626e7811aee5b314cd15cb21319c9bbbdb',
        {
            'page-setup-footer-fixed-bottom',
            'page-setup-header-fixed-top',
        },
    ),
    'feature-pagination-fixed-1': (
        'feature-pagination',
        'fbf62c25bb28461b5c12813d509cd9d8369b912103581e83ff4a1082ca4ff361',
        {
            'pagination-space-before-after-46',
            'pagination-space-before-manual-break',
        },
    ),
    'feature-section-breaks-fixed-1': (
        'feature-section-breaks',
        'e1e7768779ad12e50d8a2017833b7b45f64791bfc666719b1c4d25d48a07dc97',
        {
            'section-continuous-columns-overflow',
            'section-continuous-margins',
            'section-next-column',
            'section-type-continuous',
        },
    ),
    'feature-styles-fixed-1': (
        'feature-styles',
        'f6ddc2695114e0c5e499ba6a62619c2f1e99818b8695b46aada8fa116b41ab22',
        {
            'style-heading-body',
        },
    ),
}


def check_inputs():
    """Require every committed input to be the generator's exact output."""
    seen = set()
    with TemporaryDirectory() as scratch:
        for group, (cohort, _, names) in CAPTURES.items():
            generated = dict(cases(cohort))
            for name in sorted(names):
                fixture = f'{PREFIX}{name}'
                require(fixture not in seen, f'{fixture}: registered twice')
                seen.add(fixture)
                require(fixture in generated, f'{group}: {fixture} has no generator case')
                expected = Path(scratch) / 'expected.docx'
                write(expected, generated[fixture])
                require(expected.read_bytes() == (FIXTURES / f'{fixture}.docx').read_bytes(),
                        f'{fixture}: committed DOCX differs from its generator')
    return len(seen)


def check(output_directory, native_executable):
    count = check_inputs()
    print(f'{count} page-layout feature inputs regenerate byte-for-byte')
    for group, (_, digest, names) in CAPTURES.items():
        archive = CAPTURE_ROOT / group / f'word-{WORD_VERSION}-print-layout.zip'
        check_capture(archive, digest, {f'{PREFIX}{name}' for name in names}, output_directory,
                      native_executable, True, ('--without-page-image',), print_layout_only=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path)
    args = parser.parse_args()
    check(args.output_directory.resolve(),
          args.native_executable.resolve() if args.native_executable else None)
