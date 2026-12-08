
from pathlib import Path
import unittest
from unittest.mock import patch

import check_windows_manual_page_breaks as oracle


class PictureTabSelectionTests(unittest.TestCase):
    def selected(self, mode):
        with patch.object(oracle, 'check_capture') as capture:
            oracle.check_bordered_proportional_pictures(
                Path('unused-output'), Path('unused-renderer'), False, picture_tab_mode=mode,
            )
        groups = {}
        for call in capture.call_args_list:
            group = call.args[0].parent.name
            self.assertNotIn(group, groups)
            self.assertTrue(call.args[2], group)
            groups[group] = (call.args, call.kwargs)
        return groups

    def test_early_gate_and_later_full_run_cover_each_capture_once(self):
        full = self.selected('include')
        focused = self.selected('only')
        remaining = self.selected('skip')
        self.assertEqual(set(focused), oracle.PICTURE_TAB_REGRESSION_GROUPS)
        self.assertFalse(set(focused) & set(remaining))
        self.assertEqual(full, {**focused, **remaining})

        required = (
            'decimal-picture', 'integer-picture', 'tab-words', 'aligned-tabs', 'indented-tabs',
            'positional-picture', 'positional-indent',
            'ptab-column-spaces', 'ptab-column-unkept',
            'ptab-line',
            'ptab-line-edge',
            'ptab-line-edge-indent',
            'ptab-line-edge-unkept', 'ptab-line-edge-unequal',
            'ptab-line-edge-keep-lines', 'ptab-line-edge-keep-lines-unkept',
            'ptab-line-edge-keep-lines-no-widow',
            'ptab-line-edge-keep-lines-no-widow-kept',
            'ptab-kept-flow-equal',
            'ptab-kept-flow-right-margin-uneven',
            'ptab-kept-flow-right-thin-figure',
            'ptab-kept-flow-right-margin-ascii',
            'ptab-kept-flow-right-margin-indented',
            'ptab-kept-flow-left-uneven-indent',
            'ptab-kept-flow-right-single-indent',
            'ptab-kept-flow-center-uneven-indent',
            'ptab-kept-flow-right-uneven-indent',
            'ptab-kept-line-right-indent',
            'ptab-kept-flow-right-indent-blanks',
            'ptab-kept-flow-right-indent',
            'ptab-kept-flow-right-ascii-mix',
            'ptab-kept-flow-left-space-mix',
            'ptab-kept-flow-center-ascii-mix',
            'ptab-kept-flow-center-indent',
            'ptab-kept-flow-room-mixed',
            'ptab-kept-flow-wide-mixed',
            'ptab-kept-flow-right-spaces',
            'ptab-kept-flow-space-controls',
            'ptab-kept-flow-wide-last-typographic-spaces',
            'ptab-kept-flow-wide-last-unicode-spaces',
            'ptab-kept-flow-wide-last-indent',
            'ptab-kept-flow-wide-last-room-blank-length',
            'ptab-kept-flow-wide-last-blank-length',
            'ptab-kept-flow-wide-last-room',
            'ptab-kept-flow-wide-last',
            'ptab-kept-flow-reversed',
            'ptab-kept-flow-linked',
            'ptab-left-flow-keep-widow',
            'ptab-kept-flow-breaks',
            'ptab-left-breaks',
            'ptab-page-trailing',
            'ptab-column-trailing',
            'ptab-line-edge-narrow-keep-lines',
            'ptab-line-edge-keep-lines-spaces',
            'ptab-roomy-line-spaces',
            'ptab-line-edge-crossed',
            'ptab-line-edge-unequal-indent',
            'ptab-line-unkept', 'ptab-line-single',
            'ptab-roomy-line',
            'ptab-page',
            'ptab-page-unkept', 'ptab-page-single',
        )
        for name in required:
            group = f'proportional-picture-border-mix-{name}'
            args, kwargs = focused[group]
            self.assertTrue(args[2], group)
            self.assertTrue(kwargs['independent_print_layout'])
            self.assertIs(kwargs['compare_vector_shapes'], oracle.compare_bordered_picture_bounds)

    def test_print_layout_only_captures_use_the_word_emf_and_system_fonts(self):
        focused = self.selected('only')
        for label in (
            'kept-flow-right-margin-signed', 'kept-flow-right-indent-signed',
            'kept-flow-right-margin-first-line', 'kept-flow-right-indent-first-line',
            'kept-flow-right-margin-cross-indent', 'kept-flow-right-indent-cross-indent',
            'kept-flow-right-margin-hang-depth',
            'kept-flow-right-hang-wide-mid', 'kept-room-right-hang-margin', 'kept-room-right-hang-indent',
            'kept-room-right-signed',
            'kept-tab-after-br', 'kept-tab-after-col',
            'kept-tab-after-br-medium-math-ideo',
            'kept-tab-after-br-punctuation-ideo',
            'kept-tab-after-br-sixth-ideo',
            'kept-tab-after-page-medium-math-ideo',
            'kept-tab-after-page-punctuation-ideo',
            'kept-tab-after-page-sixth-ideo',
            'kept-tab-after-br-ideo-medium-math',
            'kept-tab-after-br-ideo-punctuation',
            'kept-tab-after-br-ideo-sixth',
            'kept-tab-after-col-medium-math-ideo',
            'kept-tab-after-col-medium-math-only',
            'kept-tab-after-col-punctuation-ideo',
            'kept-tab-after-col-punctuation-only',
            'kept-tab-after-col-sixth-ideo',
            'kept-tab-after-col-sixth-only',
            'kept-tab-after-col-third-double',
            'kept-tab-after-col-ideo-medium-math',
            'kept-tab-after-col-ideo-punctuation',
            'kept-tab-after-col-ideo-sixth',
            'kept-tab-after-page-ideo-medium-math',
            'kept-tab-after-page-ideo-punctuation',
            'kept-tab-after-page-ideo-sixth',
            'kept-tab-after-br-medium-math-only',
            'kept-tab-after-br-punctuation-only',
            'kept-tab-after-br-sixth-only',
            'kept-tab-after-page-medium-math-only',
            'kept-tab-after-page-punctuation-only',
            'kept-tab-after-page-sixth-only',
            'kept-tab-after-page-third-double',
            'kept-tab-after-br-emquad',
            'kept-tab-after-br-enquad',
            'kept-tab-after-br-ideo-quarter',
            'kept-tab-after-page-ideo-quarter',
            'kept-tab-after-br-ideo-hair',
            'kept-tab-after-br-ideo-third',
            'kept-tab-after-br-quarter-ideo',
            'kept-tab-after-br-quarter-only',
            'kept-tab-after-br-third-double',
            'kept-tab-after-col-ideo-quarter',
            'kept-tab-after-page-ideo-hair',
            'kept-tab-after-page-ideo-third',
            'kept-tab-after-page-quarter-ideo',
            'kept-tab-after-page-quarter-only',
            'kept-tab-after-br-ideo-emquad',
            'kept-tab-after-br-ideo-enquad',
            'kept-tab-after-page-ideo-emquad',
            'kept-tab-after-page-ideo-enquad',
            'kept-tab-quarter-para-end',
            'kept-tab-after-br-hair-ideo',
            'kept-tab-after-page-hair-ideo',
            'kept-tab-after-br-third-ideo',
            'kept-tab-after-page-third-ideo',
            'kept-tab-after-br-en-only',
            'kept-tab-after-br-em-only',
            'kept-tab-after-page-en-only',
            'kept-tab-after-page-em-only',
            'kept-tab-after-col-enquad',
            'kept-tab-after-col-emquad',
            'kept-tab-after-br-third-only',
            'kept-tab-after-page-enquad',
            'kept-tab-after-page-emquad',
            'kept-tab-after-br-ideo-nbsp-narrow',
            'kept-tab-after-page-ideo-nbsp-narrow',
            'kept-tab-after-col-ideo-nbsp-narrow',
            'kept-tab-after-page-fig-ideo',
            'kept-tab-after-col-ideo-fig',
            'kept-tab-after-br-narrow-nbsp-ideo',
            'kept-tab-after-page-narrow-nbsp-ideo',
            'kept-tab-after-col-narrow-nbsp-ideo',
            'kept-tab-after-br-narrow-ideo-em',
            'kept-tab-after-page-narrow-ideo-em',
            'kept-tab-after-br-em-narrow-ideo',
            'kept-tab-after-page-em-narrow-ideo',
            'kept-tab-after-br-fig-ideo-pair',
            'kept-tab-after-page-fig-ideo-pair',
            'kept-tab-after-col-fig-ideo-pair',
            'kept-tab-after-br-ideo-fig-pair',
            'kept-tab-after-page-ideo-fig-pair',
            'kept-tab-after-col-ideo-fig-pair',
            'kept-tab-after-br-fig-ideo-em',
            'kept-tab-after-page-fig-ideo-em',
            'kept-tab-after-br-em-fig-ideo',
            'kept-tab-after-page-em-fig-ideo',
            'kept-tab-after-page-fig-only',
            'kept-tab-after-col-fig-only',
            'kept-tab-after-page-fig-em',
            'kept-tab-after-col-fig-em',
            'kept-tab-after-page-narrow-fig-pair',
            'kept-tab-after-col-narrow-fig-pair',
            'kept-tab-after-page-fig-narrow-pair',
            'kept-tab-after-col-fig-narrow-pair',
            'kept-tab-after-br-narrow-ideo-pair',
            'kept-tab-after-page-narrow-ideo-pair',
            'kept-tab-after-col-narrow-ideo-pair',
            'kept-tab-after-page-ideo-fig',
            'kept-tab-after-col-fig-ideo',
            'kept-tab-after-page-ideo-narrow-pair',
            'kept-tab-after-col-ideo-narrow-pair',
            'kept-tab-after-page-narrow-ideo',
            'kept-tab-after-col-ideo-narrow',
            'kept-tab-after-page-ideo-narrow',
            'kept-tab-after-col-narrow-ideo',
            'kept-tab-after-page-narrow-only',
            'kept-tab-after-col-narrow-only',
            'kept-tab-after-br-narrow-ideo',
            'kept-tab-after-br-ideo-narrow',
            'kept-tab-after-br-ideo-narrow-pair',
            'kept-tab-after-br-ideo-nbsp',
            'kept-tab-after-page-ideo-nbsp',
            'kept-tab-after-col-nbsp-ideo',
            'kept-tab-after-br-narrow-only',
            'kept-tab-after-br-fig-only',
            'kept-tab-after-br-nbsp-ideo',
            'kept-tab-after-br-wide-blanks',
            'kept-tab-after-br-ideo-only',
            'kept-tab-after-br-wide-fig',
            'kept-tab-after-br-fig-wide',
            'kept-tab-after-br-nbsp-thin',
            'kept-tab-after-page-nbsp',
            'kept-tab-after-col-wide-blanks',
            'kept-tab-after-br-nbsp-empty',
            'kept-tab-after-br-mixed',
            'kept-tab-after-col-nbsp',
            'kept-tab-after-page-fig',
            'kept-tab-after-br-nbsp',
            'kept-tab-after-col-fig',
            'kept-tab-after-page-wide',
            'kept-tab-after-br-ascii',
            'kept-tab-after-br-space',
            'kept-tab-after-br-empty',
            'kept-tab-after-page-empty',
            'kept-tab-after-col-empty',
            'kept-tab-after-br-no-tab',
            'kept-tab-after-page-no-tab',
            'kept-tab-after-col-no-tab',
            'kept-tab-after-br-wide-text',
            'kept-tab-after-page-default',
            'kept-tab-after-page-center',
            'kept-tab-after-br-default',
            'kept-tab-after-br-behind',
            'kept-tab-after-col-default',
            'kept-tab-after-col-behind',
            'kept-tab-after-br-left-near',
            'kept-tab-after-br-left-center',
            'kept-tab-after-br-right',
            'kept-tab-after-br-decimal',
            'kept-tab-after-col-left-near',
            'kept-tab-after-col-left-center',
            'kept-tab-after-col-right',
            'kept-tab-after-col-decimal',
            'kept-tab-after-br-center',
            'kept-tab-after-br-center-left',
            'kept-tab-after-col-center',
            'kept-tab-after-col-center-left',
            'kept-tab-two-left', 'kept-tab-two-center',
            'kept-tab-center-before', 'kept-tab-right-edge',
            'kept-tab-dec-out', 'kept-tab-cont-text',
            'kept-tab-pos-in', 'kept-tab-pos-out',
            'kept-tab-pos-edge', 'kept-tab-pos-far', 'kept-tab-edge-heights',
            'kept-tab-pos-near',
            'kept-tab-nbsp',
            'kept-tab-shy-blanks',
            'kept-tab-fig-blanks',
            'kept-tab-med-blanks',
            'kept-hair-end',
            'kept-narrow-nbsp',
            'kept-next-words',
            'kept-tab-wide-end',
            'kept-room-right-tab-right-out', 'kept-room-right-tab-left-out',
            'kept-room-right-end-space', 'kept-room-right-end-nbsp',
            'kept-flow-right-hang-tight-mid',
            'kept-flow-right-hang-tight-first',
            'loose-line-right-hang',
            'loose-flow-right-hang',
            'kept-flow-center-hang',
            'kept-flow-left-hang',
            'kept-line-right-hang-margin',
            'kept-line-right-hang-indent',
            'kept-flow-right-margin-mixed-lines', 'kept-flow-right-indent-mixed-lines',
        ):
            with self.subTest(group=label):
                args, kwargs = focused[f'proportional-picture-border-mix-ptab-{label}']
                self.assertEqual(len(args[2]), 9 if label == 'kept-tab-edge-heights' else 8)
                self.assertTrue(args[0].name.endswith('-print-layout.zip'))
                self.assertTrue(args[5])
                self.assertTrue(kwargs['independent_print_layout'])
                self.assertTrue(kwargs['print_layout_only'])
                self.assertNotIn('compare_vector_shapes', kwargs)

    def test_missing_early_gate_registration_fails_before_running_a_renderer(self):
        groups = oracle.PICTURE_TAB_REGRESSION_GROUPS | {'missing-picture-tab-group'}
        with patch.object(oracle, 'PICTURE_TAB_REGRESSION_GROUPS', groups):
            with patch.object(oracle, 'check_capture') as capture:
                with self.assertRaisesRegex(ValueError, 'missing-picture-tab-group'):
                    oracle.check_bordered_proportional_pictures(
                        Path('unused-output'), None, False, picture_tab_mode='only',
                    )
                capture.assert_not_called()


if __name__ == '__main__':
    unittest.main()
