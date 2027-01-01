use jade_xlsx_headless_api::{CellInput, CellView};
use jade_xlsx_headless_editor::HeadlessWorkbook;
use jade_xlsx_reader::ArrayFormulaKind;

const RELATIVE_NUMBER_TOLERANCE: f64 = 2e-14;

// Windows Excel captured yearless dates (e.g. "2 /3") in 2026. Use the
// same year for both imported and reauthored formulas, in either date system.
const CAPTURE_TIME_MS: i64 = 1_782_873_000_000; // 2026-07-01 02:30 UTC

#[test]
fn windows_excel_reference_union_aggregation() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reference-union-aggregation.xlsx"
    ));
}

#[test]
fn windows_excel_reference_union_index() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reference-union-index.xlsx"
    ));
}

#[test]
fn windows_excel_reference_union_errors() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reference-union-errors.xlsx"
    ));
}

#[test]
fn windows_excel_reference_union_scalars() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reference-union-scalars.xlsx"
    ));
}

#[test]
fn windows_excel_range_endpoint_errors() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-range-endpoint-errors.xlsx"
    ));
}

#[test]
fn windows_excel_qualified_defined_names() {
    compare_formulas_from_saved_and_entered_text(include_bytes!(
        "../../../public/fixtures/windows-excel-qualified-defined-names.xlsx"
    ));
}

#[test]
fn windows_excel_backslash_defined_names() {
    compare_formulas_from_saved_and_entered_text(include_bytes!(
        "../../../public/fixtures/windows-excel-backslash-defined-names.xlsx"
    ));
}

#[test]
fn windows_excel_sheet_reference_case() {
    compare_formulas_from_saved_and_entered_text(include_bytes!(
        "../../../public/fixtures/windows-excel-sheet-reference-case.xlsx"
    ));
}

fn compare_formulas_from_saved_and_entered_text(bytes: &[u8]) {
    compare_imported_and_reauthored_formulas(bytes);

    let mut workbook = HeadlessWorkbook::open(bytes).unwrap();
    let rows = workbook.workbook().sheets[0].rows.len();
    let expected: Vec<_> = (2..=rows)
        .map(|row| workbook.cell("Cases", &format!("B{row}")).unwrap())
        .collect();
    let edits: Vec<_> = (2..=rows)
        .map(|row| {
            let formula = workbook
                .cell("Cases", &format!("A{row}"))
                .unwrap()
                .text
                .unwrap();
            (format!("C{row}"), CellInput::Formula(formula))
        })
        .collect();
    workbook.set_cells("Cases", &edits).unwrap();
    compare_exported_formula_results(&workbook, &expected, 'C', RELATIVE_NUMBER_TOLERANCE, |_| {
        0.0
    });
}

fn compare_imported_and_reauthored_formulas(bytes: &[u8]) {
    compare_formulas(bytes);
    compare_imported_formulas(bytes);
}

fn compare_imported_formulas(bytes: &[u8]) {
    compare_imported_formulas_with_relative_tolerance(bytes, RELATIVE_NUMBER_TOLERANCE);
}

fn compare_imported_formulas_with_relative_tolerance(bytes: &[u8], relative_tolerance: f64) {
    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel capture");
    let rows = workbook.workbook().sheets[0].rows.len();
    let expected: Vec<_> = (2..=rows)
        .map(|row| workbook.cell("Cases", &format!("B{row}")).unwrap())
        .collect();
    let summary =
        ironcalc_base::clock::with_milliseconds(CAPTURE_TIME_MS, || workbook.recalculate())
            .expect("recalculate imported Excel formulas");
    assert!(summary.skipped.is_empty(), "{:?}", summary.skipped);
    compare_exported_formula_results(&workbook, &expected, 'B', relative_tolerance, |_| 0.0);
}

#[test]
fn rounding_arguments_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-rounding-formulas.xlsx"
    ));
}

#[test]
fn search_boundaries_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-search-boundaries.xlsx"
    ));
}

#[test]
fn unicode_search_matches_excel_compatibility_version_one() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unicode-search-v1.xlsx"
    ));
}

#[test]
fn unicode_search_matches_excel_compatibility_version_two() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unicode-search-v2.xlsx"
    ));
}

#[test]
fn unicode_slices_match_excel_compatibility_version_one() {
    compare_formulas_with_tolerance(
        include_bytes!("../../../public/fixtures/windows-excel-unicode-slicing-v1.xlsx"),
        true,
        |_| 0.0,
    );
}

#[test]
fn unicode_slices_match_excel_compatibility_version_two() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unicode-slicing-v2.xlsx"
    ));
}

#[test]
fn numeric_text_coercion_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-number-coercion.xlsx"
    ));
}

#[test]
fn unicode_in_composed_formulas_matches_excel_compatibility_version_one() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unicode-core-v1.xlsx"
    ));
}

#[test]
fn unicode_in_composed_formulas_matches_excel_compatibility_version_two() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unicode-core-v2.xlsx"
    ));
}

#[test]
fn numbervalue_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numbervalue.xlsx"
    ));
}

#[test]
fn text_delimiter_arguments_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-delimiters.xlsx"
    ));
}

#[test]
fn scientific_text_coercion_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-scientific-coercion.xlsx"
    ));
}

#[test]
fn numeric_comparisons_and_lookups_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-small-comparisons.xlsx"
    ));
}

#[test]
fn xlookup_array_arguments_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xlookup-arrays.xlsx"
    ));
}

#[test]
fn text_splits_and_case_matching_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-textsplit.xlsx"
    ));
}

#[test]
fn left_and_right_match_excel_compatibility_version_one() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unicode-edges-v1.xlsx"
    ));
}

#[test]
fn left_and_right_match_excel_compatibility_version_two() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unicode-edges-v2.xlsx"
    ));
}

#[test]
fn calculation_error_caches_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-calc-errors.xlsx"
    ));
}

#[test]
fn substitute_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-substitute.xlsx"
    ));
}

#[test]
fn date_arguments_match_windows_excel_in_the_1900_system() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-1900.xlsx"
    ));
}

#[test]
fn date_arguments_match_windows_excel_in_the_1904_system() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-1904.xlsx"
    ));
}

#[test]
fn text_case_and_exact_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-case.xlsx"
    ));
}

#[test]
fn month_shifts_match_windows_excel_in_the_1900_system() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-month-shifts-1900.xlsx"
    ));
}

#[test]
fn month_shifts_match_windows_excel_in_the_1904_system() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-month-shifts-1904.xlsx"
    ));
}

#[test]
fn time_components_match_windows_excel_in_the_1900_system() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-1900.xlsx"
    ));
}

#[test]
fn time_components_match_windows_excel_in_the_1904_system() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-1904.xlsx"
    ));
}

#[test]
fn numeric_aggregates_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-aggregate-coercion.xlsx"
    ));
}

#[test]
fn rounding_at_numeric_boundaries_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-rounding-boundaries.xlsx"
    ));
}

#[test]
fn integer_division_boundaries_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-division-boundaries.xlsx"
    ));
}

#[test]
fn arithmetic_and_power_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-arithmetic.xlsx"
    ));
}

#[test]
fn arithmetic_precision_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-arithmetic-precision.xlsx"
    ));
}

#[test]
fn fractional_powers_and_reciprocals_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-fractional-powers.xlsx"
    ));
}

#[test]
fn matrix_functions_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-matrix-functions.xlsx"
    ));
}

#[test]
fn windows_excel_munit_arguments() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-munit-arguments.xlsx");
    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel MUNIT capture");
    let expected: Vec<_> = (2..=26)
        .map(|row| workbook.cell("Cases", &format!("B{row}")).unwrap())
        .collect();

    let summary = workbook
        .recalculate()
        .expect("recalculate both formula modes");
    assert!(summary.skipped.is_empty(), "{:?}", summary.skipped);
    compare_exported_formula_results(&workbook, &expected, 'B', RELATIVE_NUMBER_TOLERANCE, |_| {
        0.0
    });

    let array_mode_case = &expected[2];
    workbook
        .set(
            "Cases",
            "C4",
            CellInput::Formula(array_mode_case.formula.clone().unwrap()),
        )
        .expect("enter a new MUNIT formula");
    assert_eq!(
        workbook.cell("Cases", "C4").unwrap().number,
        array_mode_case.number
    );
}

#[test]
fn dispersion_functions_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dispersion.xlsx"
    ));
}

#[test]
fn rate_matches_windows_excel() {
    compare_formulas_with_tolerance(
        include_bytes!("../../../public/fixtures/windows-excel-rate.xlsx"),
        false,
        // Excel stops iterating within 1e-7. Keep a tighter bound on the raw
        // RATE results and use the normal comparison for formula controls.
        |formula| {
            if formula.starts_with("RATE(") {
                1e-8
            } else {
                0.0
            }
        },
    );
}

#[test]
fn criteria_range_geometry_and_arrays_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-ranges.xlsx"
    ));
}

#[test]
fn paired_statistics_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-paired-statistics.xlsx"
    ));
}

#[test]
fn stacking_blank_cells_and_omitted_arguments_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-stack-arguments.xlsx"
    ));
}

#[test]
fn sequence_rounding_and_errors_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sequence.xlsx"
    ));
}

#[test]
fn array_string_rendering_and_scalar_transposition_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-array-text.xlsx"
    ));
}

#[test]
fn array_selectors_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-array-selectors.xlsx"
    ));
}

#[test]
fn wrap_arrays_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-wrap-arrays.xlsx"
    ));
}

#[test]
fn sortby_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sortby.xlsx"
    ));
}

#[test]
fn filter_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-filter.xlsx"
    ));
}

#[test]
fn array_reshape_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-array-reshape.xlsx"
    ));
}

#[test]
fn sort_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sort.xlsx"
    ));
}

#[test]
fn unique_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unique.xlsx"
    ));
}

#[test]
fn xmatch_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xmatch.xlsx"
    ));
}

#[test]
fn composed_array_functions_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-array-compositions.xlsx"
    ));
}

#[test]
fn text_affix_arrays_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-affix-arrays.xlsx"
    ));
}

#[test]
fn unique_width_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unique-width.xlsx"
    ));
}

#[test]
fn group_and_pivot_filters_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-group-pivot-filter.xlsx"
    ));
}

#[test]
fn pivotby_relative_modes_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-relative.xlsx"
    ));
}

#[test]
fn group_and_pivot_reducers_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-group-pivot-reducers.xlsx"
    ));
}

#[test]
fn pivotby_inferred_value_headers_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-inferred-headers.xlsx"
    ));
}

#[test]
fn pivotby_value_sorting_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-value-sorting.xlsx"
    ));
}

#[test]
fn groupby_scalar_options_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-groupby-scalar-options.xlsx"
    ));
}

#[test]
fn xlookup_search_modes_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xlookup-search.xlsx"
    ));
}

#[test]
fn xlookup_lift_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xlookup-lift.xlsx"
    ));
}

#[test]
fn xlookup_reference_context_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xlookup-reference.xlsx"
    ));
}

#[test]
fn textsplit_array_inputs_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-textsplit-arrays.xlsx"
    ));
}

#[test]
fn windows_excel_count_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-count-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_order_statistics() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-order-statistics.xlsx"
    ));
}

#[test]
fn windows_excel_percentile_ranks() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-percentile-ranks.xlsx"
    ));
}

#[test]
fn windows_excel_pivotby_headings() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-headings.xlsx"
    ));
}

#[test]
fn windows_excel_match() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-match.xlsx"
    ));
}

#[test]
fn match_argument_error_priority_matches_windows_excel() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-match-error-priority.xlsx"
    ));
}

#[test]
fn match_formatted_type_matches_windows_excel() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-match-formatted-type.xlsx"
    ));
}

#[test]
fn windows_excel_xlookup_fallback_reference() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xlookup-fallback-reference.xlsx"
    ));
}

#[test]
fn windows_excel_unique_combining() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unique-combining.xlsx"
    ));
}

#[test]
fn windows_excel_rank_reference() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-rank-reference.xlsx"
    ));
}

#[test]
fn windows_excel_pivotby_multivalue_sort() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-multivalue-sort.xlsx"
    ));
}

#[test]
fn windows_excel_pivotby_subtotals() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-subtotals.xlsx"
    ));
}

#[test]
fn windows_excel_if_references() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-if-references.xlsx"
    ));
}

#[test]
fn windows_excel_frequency_mode() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-frequency-mode.xlsx"
    ));
}

#[test]
fn windows_excel_pivotby_hierarchy_sort() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-hierarchy-sort.xlsx"
    ));
}

#[test]
fn windows_excel_pivotby_sorted_title() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-sorted-title.xlsx"
    ));
}

#[test]
fn windows_excel_pivotby_generated_headings() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-generated-headings.xlsx"
    ));
}

#[test]
fn windows_excel_unique_canonical() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unique-canonical.xlsx"
    ));
}

#[test]
fn windows_excel_pivotby_sort_vectors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pivotby-sort-vectors.xlsx"
    ));
}

#[test]
fn windows_excel_unique_compatibility() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unique-compatibility.xlsx"
    ));
}

#[test]
fn windows_excel_unique_hangul() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unique-hangul.xlsx"
    ));
}

#[test]
fn windows_excel_regression_layout() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-regression-layout.xlsx"
    ));
}

#[test]
fn windows_excel_convert() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-convert.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_schedule() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-schedule.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_schedule_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-schedule-1904.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-arguments.xlsx"
    ));
}

#[test]
fn coupon_selectors_match_windows_excel_in_the_1900_system() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-coupon-selectors.xlsx");
    compare_in_place_formulas(bytes, 2..=169, 4, 0);
}

#[test]
fn coupon_selectors_match_windows_excel_in_the_1904_system() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-coupon-selectors-1904.xlsx");
    compare_in_place_formulas(bytes, 2..=169, 4, 0);
}

#[test]
fn bond_duration_arguments_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-bond-duration-arguments.xlsx");
    compare_in_place_formulas(bytes, 2..=183, 2, 0);
}

#[test]
fn bond_duration_array_arguments_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-bond-duration-array-arguments.xlsx");
    compare_in_place_formulas(bytes, 2..=53, 0, 0);
}

#[test]
fn bond_duration_cse_matches_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-bond-duration-cse.xlsx");
    // Column B refers to every result, including the array followers.
    compare_in_place_formulas(bytes, 2..=101, 50, 50);
}

#[test]
fn windows_excel_coupon_references() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-references.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_references_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-references-1904.xlsx"
    ));
}

#[test]
fn windows_excel_groupby_headers() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-groupby-headers.xlsx"
    ));
}

#[test]
fn windows_excel_regression_data() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-regression-data.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_calculation() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-calculation.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_calculation_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-calculation-1904.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_epoch() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-epoch.xlsx"
    ));
}

#[test]
fn windows_excel_coupon_epoch_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-coupon-epoch-1904.xlsx"
    ));
}

#[test]
fn windows_excel_complex_aggregates() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-aggregates.xlsx"
    ));
}

#[test]
fn windows_excel_groupby_sort_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-groupby-sort-order.xlsx"
    ));
}

#[test]
fn windows_excel_groupby_sort_vectors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-groupby-sort-vectors.xlsx"
    ));
}

#[test]
fn windows_excel_regression_cse_options() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-regression-options.xlsx");
    compare_in_place_formulas(bytes, 2..=33, 3, 32);
}

#[test]
fn cse_output_axes_match_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-cse-output-axes.xlsx");
    // Column B refers to every result, including the array followers.
    compare_in_place_formulas(bytes, 2..=153, 32, 32);
}

#[test]
fn windows_excel_npv_cse() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-npv-cse.xlsx");
    compare_in_place_formulas(bytes, 2..=4, 5, 3);
}
#[test]
fn windows_excel_annuity_arrays() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-annuity-arrays.xlsx");
    compare_in_place_formulas(bytes, 2..=25, 0, 24);
}

#[test]
fn windows_excel_formula_info_cse() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-formula-info-cse.xlsx");
    compare_in_place_formulas(bytes, 2..=57, 5, 56);
}

#[test]
fn windows_excel_formula_query_nested() {
    compare_imported_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-formula-query-nested.xlsx"
    ));
}

#[test]
fn unary_full_columns_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-unary-full-columns-cse.xlsx");
    compare_in_place_formulas(bytes, 2..=10, 0, 9);
}

#[test]
fn choose_single_cell_indices_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-choose-single-cell-indices.xlsx");
    compare_in_place_formulas(bytes, 2..=148, 8, 147);
}

#[test]
fn choose_fraction_indices_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-choose-fraction-indices.xlsx");
    compare_in_place_formulas(bytes, 2..=180, 2, 0);
}

#[test]
fn choose_clock_indices_match_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-choose-clock-indices.xlsx");
    compare_in_place_formulas(bytes, 2..=330, 2, 0);
}

#[test]
fn countblank_reference_arguments_match_windows_excel() {
    let bytes = include_bytes!(
        "../../../public/fixtures/windows-excel-countblank-reference-arguments.xlsx"
    );
    compare_in_place_formulas(bytes, 2..=35, 8, 34);
}

#[test]
fn cell_reference_errors_match_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-cell-reference-errors.xlsx");
    compare_in_place_formulas(bytes, 2..=300, 4, 0);
}

#[test]
fn cell_reference_unions_match_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-cell-reference-unions.xlsx");
    compare_in_place_formulas(bytes, 2..=270, 1, 0);
}

#[test]
fn index_argument_error_order_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-argument-error-order.xlsx"
    ));
}

#[test]
fn sqrtpi_reference_arguments_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-sqrtpi-reference-arguments.xlsx");
    compare_in_place_formulas(bytes, 2..=28, 2, 27);
}

#[test]
fn sum_index_reference_arguments_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sum-index-reference-arguments.xlsx"
    ));
}

#[test]
fn index_cse_reference_form_matches_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-index-cse-reference-form.xlsx");
    compare_in_place_formulas(bytes, 2..=217, 3, 216);
}

fn compare_in_place_formulas(
    bytes: &[u8],
    rows: std::ops::RangeInclusive<usize>,
    input_formulas: usize,
    legacy_formulas: usize,
) {
    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel formula capture");
    let expected: Vec<_> = rows
        .map(|row| workbook.cell("Cases", &format!("B{row}")).unwrap())
        .collect();
    let formulas = workbook.workbook().sheets[0].array_formulas.clone();
    assert_eq!(formulas.len(), legacy_formulas);
    assert!(formulas
        .iter()
        .all(|array| array.kind == ArrayFormulaKind::Legacy));

    // Recalculate the imported formulas in place to keep their legacy array context.
    let summary = workbook
        .recalculate()
        .expect("recalculate imported Excel formulas");
    assert!(summary.skipped.is_empty(), "{:?}", summary.skipped);
    assert_eq!(
        summary.refreshed + summary.unchanged,
        expected.len() + input_formulas
    );
    let reopened = compare_exported_formula_results(
        &workbook,
        &expected,
        'B',
        RELATIVE_NUMBER_TOLERANCE,
        |_| 0.0,
    );
    assert_eq!(reopened.workbook().sheets[0].array_formulas, formulas);
}

#[test]
fn windows_excel_trimmean() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean.xlsx"
    ));
}

#[test]
fn windows_excel_trimmean_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean-controls.xlsx"
    ));
}

#[test]
fn windows_excel_offset_geometry() {
    compare_imported_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-offset-geometry.xlsx"
    ));
}

#[test]
fn windows_excel_offset_fractions() {
    compare_imported_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-offset-fractions.xlsx"
    ));
}

#[test]
fn offset_operand_text_matches_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-offset-operand-text.xlsx");
    compare_in_place_formulas(bytes, 2..=340, 2, 0);
}

#[test]
fn windows_excel_radix_places() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-places.xlsx"
    ));
}

#[test]
fn windows_excel_radix_places_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-places-controls.xlsx"
    ));
}

#[test]
fn windows_excel_index_reference() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-reference.xlsx"
    ));
}

#[test]
fn windows_excel_index_reference_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-reference-controls.xlsx"
    ));
}

#[test]
fn windows_excel_index_formatted_selectors_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-formatted-selectors-1900.xlsx"
    ));
}

#[test]
fn windows_excel_index_formatted_selectors_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-formatted-selectors-1904.xlsx"
    ));
}

#[test]
fn windows_excel_index_era_selectors_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-era-selectors-1900.xlsx"
    ));
}

#[test]
fn windows_excel_index_era_selectors_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-era-selectors-1904.xlsx"
    ));
}

#[test]
fn windows_excel_index_integer_boundaries() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-index-integer-boundaries.xlsx"
    ));
}

#[test]
fn three_dimensional_reference_geometry_matches_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-three-dimensional-geometry.xlsx");
    compare_in_place_formulas(bytes, 2..=131, 0, 0);
}

#[test]
fn row_and_column_references_match_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-row-column-references.xlsx");
    compare_in_place_formulas(bytes, 2..=55, 2, 0);
}

#[test]
fn row_and_column_references_in_cse_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-row-column-references-cse.xlsx");
    compare_in_place_formulas(bytes, 2..=61, 2, 60);
}

#[test]
fn rows_and_columns_reference_extents_match_windows_excel() {
    let bytes = include_bytes!(
        "../../../public/fixtures/windows-excel-rows-columns-reference-extents.xlsx"
    );
    compare_in_place_formulas(bytes, 2..=77, 4, 0);
}

#[test]
fn isref_three_dimensional_references_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-isref-three-dimensional.xlsx");
    compare_in_place_formulas(bytes, 2..=56, 1, 0);
}

#[test]
fn isref_three_dimensional_references_in_cse_match_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-isref-three-dimensional-cse.xlsx");
    compare_in_place_formulas(bytes, 2..=56, 1, 55);
}

#[test]
fn windows_excel_choose_grid() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-choose-grid.xlsx"
    ));
}

#[test]
fn windows_excel_treasury_dates() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-treasury-dates.xlsx"
    ));
}

#[test]
fn windows_excel_radix_digits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-digits.xlsx"
    ));
}

#[test]
fn windows_excel_radix_digits_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-digits-controls.xlsx"
    ));
}

#[test]
fn windows_excel_radix_error_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-error-order.xlsx"
    ));
}

#[test]
fn windows_excel_lookup_duplicates() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-lookup-duplicates.xlsx"
    ));
}

#[test]
fn windows_excel_prob_pairs() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-prob-pairs.xlsx"
    ));
}

#[test]
fn windows_excel_prob_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-prob-controls.xlsx"
    ));
}

#[test]
fn windows_excel_prob_precision() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-prob-precision.xlsx"
    ));
}

#[test]
fn windows_excel_prob_singleton() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-prob-singleton.xlsx"
    ));
}

#[test]
fn windows_excel_db_ddb_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-ddb-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_tbill_negative_price() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-tbill-negative-price.xlsx"
    ));
}

#[test]
fn windows_excel_vdb_schedule() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-vdb-schedule.xlsx"
    ));
}

#[test]
fn windows_excel_vdb_options() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-vdb-options.xlsx"
    ));
}

#[test]
fn windows_excel_treasury_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-treasury-1904.xlsx"
    ));
}

#[test]
fn windows_excel_treasury_1900_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-treasury-1900-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_treasury_1904_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-treasury-1904-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_arabic() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-arabic.xlsx"
    ));
}

#[test]
fn windows_excel_arabic_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-arabic-controls.xlsx"
    ));
}

#[test]
fn windows_excel_roman_options() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-roman-options.xlsx"
    ));
}

#[test]
fn windows_excel_roman_controls() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-roman-controls.xlsx");
    compare_in_place_formulas(bytes, 2..=21, 1, 0);
}

#[test]
fn windows_excel_roman_array_modes() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-roman-array-modes.xlsx");
    compare_in_place_formulas(bytes, 2..=23, 0, 16);

    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel array capture");
    let golden = [("E2", "B2"), ("E3", "B3"), ("F2", "B4"), ("F3", "B5")]
        .map(|(address, recorded)| (address, workbook.cell("Cases", recorded).unwrap()));
    workbook
        .set_cells(
            "Cases",
            &[
                ("E2".into(), CellInput::Formula("ROMAN(499,AA3:AA4)".into())),
                ("F2".into(), CellInput::Formula("ARABIC(AB3:AB4)".into())),
            ],
        )
        .expect("calculate new spill formulas");
    let saved = workbook.export_bytes().expect("export new spill formulas");
    let reopened = HeadlessWorkbook::open(&saved).expect("open exported arrays");
    for book in [&workbook, &reopened] {
        for (address, expected) in &golden {
            let actual = book.cell("Cases", address).unwrap();
            assert_eq!(
                (actual.kind, actual.number, actual.text),
                (expected.kind, expected.number, expected.text.clone()),
                "{address}",
            );
        }
        let arrays = &book.workbook().sheets[0].array_formulas;
        for anchor in ["E2", "F2"] {
            assert!(
                arrays.iter().any(|array| {
                    array.anchor == jade_xlsx_reader::CellRef::parse(anchor).unwrap()
                        && array.kind == ArrayFormulaKind::Dynamic
                }),
                "{anchor} is a dynamic array"
            );
        }
    }
}

#[test]
fn windows_excel_calendar_holidays() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-calendar-holidays.xlsx"
    ));
}

#[test]
fn windows_excel_calendar_holiday_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-calendar-holiday-controls.xlsx"
    ));
}

#[test]
fn windows_excel_calendar_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-calendar-1900.xlsx"
    ));
}

#[test]
fn windows_excel_calendar_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-calendar-1904.xlsx"
    ));
}

#[test]
fn windows_excel_seriessum() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-seriessum.xlsx"
    ));
}

#[test]
fn windows_excel_seriessum_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-seriessum-controls.xlsx"
    ));
}

#[test]
fn windows_excel_seriessum_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-seriessum-order.xlsx"
    ));
}

#[test]
fn windows_excel_npv() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-npv.xlsx"
    ));
}

#[test]
fn windows_excel_npv_overflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-npv-overflow.xlsx"
    ));
}

#[test]
fn windows_excel_discrete_distribution_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-discrete-distribution-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_binom_range() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binom-range.xlsx"
    ));
}

#[test]
fn windows_excel_binom_inverse() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binom-inverse.xlsx"
    ));
}

#[test]
fn windows_excel_binomial_counts() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binomial-counts.xlsx"
    ));
}

#[test]
fn windows_excel_weeknum_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weeknum-1900.xlsx"
    ));
}

#[test]
fn windows_excel_weeknum_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weeknum-controls.xlsx"
    ));
}

#[test]
fn windows_excel_weeknum_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weeknum-1904.xlsx"
    ));
}

#[test]
fn windows_excel_workday_offset() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-workday-offset.xlsx"
    ));
}

#[test]
fn windows_excel_workday_offset_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-workday-offset-controls.xlsx"
    ));
}

#[test]
fn windows_excel_workday_offset_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-workday-offset-1900.xlsx"
    ));
}

#[test]
fn windows_excel_workday_offset_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-workday-offset-1904.xlsx"
    ));
}

#[test]
fn windows_excel_workday_formatted_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-workday-formatted-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_workday_formatted_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-workday-formatted-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv_errors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv-errors.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv-order.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv_pairs() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv-pairs.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv_ties() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv-ties.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv_blanks() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv-blanks.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv-1904.xlsx"
    ));
}

#[test]
fn windows_excel_binomial_first_mass() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binomial-first-mass.xlsx"
    ));
}

#[test]
fn windows_excel_binomial_first_mass_subnormal() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binomial-first-mass-subnormal.xlsx"
    ));
}

#[test]
fn windows_excel_holiday_text() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-holiday-text.xlsx"
    ));
}

#[test]
fn windows_excel_networkdays_scalar_holidays() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-networkdays-scalar-holidays.xlsx"
    ));
}

#[test]
fn windows_excel_networkdays_scalar_holidays_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-networkdays-scalar-holidays-1904.xlsx"
    ));
}

#[test]
fn windows_excel_networkdays_text_origin_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-networkdays-text-origin-1900.xlsx"
    ));
}

#[test]
fn windows_excel_networkdays_text_origin_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-networkdays-text-origin-1904.xlsx"
    ));
}

#[test]
fn windows_excel_holiday_text_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-holiday-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_holiday_relative_year() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-holiday-relative-year.xlsx"
    ));
}

#[test]
fn windows_excel_weibull() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weibull.xlsx"
    ));
}

#[test]
fn windows_excel_datedif_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datedif-1900.xlsx"
    ));
}

#[test]
fn windows_excel_datedif_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datedif-1904.xlsx"
    ));
}

#[test]
fn windows_excel_datedif_anniversaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datedif-anniversaries.xlsx"
    ));
}

#[test]
fn windows_excel_datedif_anniversary_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datedif-anniversary-order.xlsx"
    ));
}

#[test]
fn windows_excel_cumulative_payments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-cumulative-payments.xlsx"
    ));
}

#[test]
fn windows_excel_chisq_tails() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-chisq-tails.xlsx"
    ));
}

#[test]
fn windows_excel_chisq_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-chisq-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_chisq_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-chisq-controls.xlsx"
    ));
}

#[test]
fn windows_excel_days_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days-1900.xlsx"
    ));
}

#[test]
fn windows_excel_days_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days-1904.xlsx"
    ));
}

#[test]
fn windows_excel_days_datedif_formatted_text_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days-datedif-formatted-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_days_datedif_formatted_text_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days-datedif-formatted-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_days_datedif_locale_text_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days-datedif-locale-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_days_datedif_locale_text_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days-datedif-locale-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_month_shift_text_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-month-shift-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_month_shift_text_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-month-shift-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_days360_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days360-1900.xlsx"
    ));
}

#[test]
fn windows_excel_days360_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days360-1904.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-1900.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-1904.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_bounds_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-bounds-1900.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_bounds_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-bounds-1904.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_text_epoch() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-text-epoch.xlsx"
    ));
}

#[test]
fn windows_excel_gamma_tails() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gamma-tails.xlsx"
    ));
}

#[test]
fn windows_excel_lognormal_tails() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-lognormal-tails.xlsx"
    ));
}

#[test]
fn windows_excel_f_tails() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-f-tails.xlsx"
    ));
}

#[test]
fn windows_excel_f_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-f-controls.xlsx"
    ));
}

#[test]
fn windows_excel_t_tails() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-t-tails.xlsx"
    ));
}

#[test]
fn windows_excel_t_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-t-controls.xlsx"
    ));
}

#[test]
fn windows_excel_chisq_nearzero() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-chisq-nearzero.xlsx"
    ));
}

#[test]
fn windows_excel_f_weighted_overflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-f-weighted-overflow.xlsx"
    ));
}

#[test]
fn windows_excel_f_denominator_density() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-f-denominator-density.xlsx"
    ));
}

#[test]
fn windows_excel_f_numeric_text() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-f-numeric-text.xlsx"
    ));
}

#[test]
fn windows_excel_f_inverse_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-f-inverse-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_annuity_precision() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-annuity-precision.xlsx"
    ));
}

#[test]
fn windows_excel_cumulative_interest_total() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-cumulative-interest-total.xlsx");
    compare_formulas_with_tolerance(bytes, false, |formula| {
        let rate = formula
            .strip_prefix("CUMIPMT(")
            .and_then(|args| args.split_once(','))
            .and_then(|(rate, _)| rate.parse::<f64>().ok());
        if rate.is_some_and(|rate| rate > 0.0 && rate <= 1e-6) && !formula.contains('=') {
            // These cases subtract payment and principal totals on a $1,000 loan.
            // The Boolean identity controls below the direct values remain exact.
            f64::EPSILON * 1_000.0
        } else {
            0.0
        }
    });
}
#[test]
fn windows_excel_ft_high_df() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-ft-high-df.xlsx"
    ));
}

#[test]
fn windows_excel_ft_high_df_density() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-ft-high-df-density.xlsx"
    ));
}

#[test]
fn windows_excel_t_near_origin() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-t-near-origin.xlsx"
    ));
}

#[test]
fn windows_excel_t_origin_threshold() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-t-origin-threshold.xlsx"
    ));
}

#[test]
fn windows_excel_weibull_scale() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weibull-scale.xlsx"
    ));
}

#[test]
fn windows_excel_gamma_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gamma-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_gamma_scale() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gamma-scale.xlsx"
    ));
}

#[test]
fn windows_excel_poisson() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-poisson.xlsx"
    ));
}

#[test]
fn windows_excel_poisson_central() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-poisson-central.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_actual_actual() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-actual-actual.xlsx"
    ));
}

#[test]
fn windows_excel_date_unit_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-unit-controls.xlsx"
    ));
}

#[test]
fn windows_excel_mirr_rate_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-mirr-rate-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_factorial_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-factorial-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_combination_permutation_limits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-combination-permutation-limits.xlsx"
    ));
}

#[test]
fn windows_excel_bessel_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bessel-order.xlsx"
    ));
}

#[test]
fn windows_excel_besselj_tiny() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-besselj-tiny.xlsx"
    ));
}

#[test]
fn windows_excel_besseli_overflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-besseli-overflow.xlsx"
    ));
}

#[test]
fn windows_excel_erf_omitted() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-erf-omitted.xlsx"
    ));
}

#[test]
fn windows_excel_hypgeom_probabilities() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-hypgeom-probabilities.xlsx"
    ));
}

#[test]
fn windows_excel_hypgeom_bounds() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-hypgeom-bounds.xlsx"
    ));
}

#[test]
fn windows_excel_beta_inverse_probability_floor() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-inverse-probability-floor.xlsx"
    ));
}

#[test]
fn windows_excel_beta_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_beta_density_endpoints() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-density-endpoints.xlsx"
    ));
}

#[test]
fn windows_excel_beta_literal_endpoints() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-literal-endpoints.xlsx"
    ));
}

#[test]
fn windows_excel_irr_input_priority() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-irr-input-priority.xlsx"
    ));
}

#[test]
fn windows_excel_multinomial_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-multinomial-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_multinomial_error_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-multinomial-error-order.xlsx"
    ));
}

#[test]
fn windows_excel_error_function_precision() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-error-function-precision.xlsx"
    ));
}

#[test]
fn windows_excel_bessel_phase_limit() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bessel-phase-limit.xlsx"
    ));
}

#[test]
fn windows_excel_trig_argument_limits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trig-argument-limits.xlsx"
    ));
}

#[test]
fn windows_excel_beta_probability_tails() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-probability-tails.xlsx"
    ));
}

#[test]
fn windows_excel_beta_symmetric_tails() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-symmetric-tails.xlsx"
    ));
}

#[test]
fn windows_excel_xirr_input_priority() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-input-priority.xlsx"
    ));
}

#[test]
fn windows_excel_beta_fractional_shapes() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-fractional-shapes.xlsx"
    ));
}

#[test]
fn windows_excel_beta_skew_quantiles() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-skew-quantiles.xlsx"
    ));
}

#[test]
fn windows_excel_xirr_iterations() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-iterations.xlsx"
    ));
}

#[test]
fn windows_excel_xirr_iteration_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-iteration-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_xirr_serial_cash_flows() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-serial-cash-flows.xlsx"
    ));
}

#[test]
fn windows_excel_xirr_reference_cash_flows() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-reference-cash-flows.xlsx"
    ));
}

#[test]
fn windows_excel_irr_convergence() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-irr-convergence.xlsx"
    ));
}

#[test]
fn windows_excel_irr_guess_bounds() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-irr-guess-bounds.xlsx"
    ));
}

#[test]
fn irr_formatted_guess_matches_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-irr-formatted-guess.xlsx");
    compare_in_place_formulas(bytes, 2..=62, 5, 0);
}

#[test]
fn fvschedule_arguments_match_windows_excel() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-fvschedule-arguments.xlsx");
    compare_in_place_formulas(bytes, 2..=158, 16, 0);
}

#[test]
fn windows_excel_xirr_nonfinite_text() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-nonfinite-text.xlsx"
    ));
}

#[test]
fn windows_excel_xirr_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-1904.xlsx"
    ));
}

#[test]
fn windows_excel_xirr_decimal_text_limits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xirr-decimal-text-limits.xlsx"
    ));
}

#[test]
fn windows_excel_fixture_input_column() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-fixture-input-column.xlsx"
    ));
}

#[test]
fn windows_excel_db_matched_errors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-matched-errors.xlsx"
    ));
}

#[test]
fn windows_excel_address_grid() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-address-grid.xlsx"
    ));
}

#[test]
fn windows_excel_address_r1c1_offsets() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-r1c1-offsets.xlsx"
    ));
}

#[test]
fn windows_excel_address_mixed_fractions() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-mixed-fractions.xlsx"
    ));
}

#[test]
fn windows_excel_address_clock_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-clock-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_address_integer_boundaries() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-integer-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_address_dated_clock_1900() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-dated-clock-1900.xlsx"
    ));
}

#[test]
fn windows_excel_address_dated_clock_1904() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-dated-clock-1904.xlsx"
    ));
}

#[test]
fn windows_excel_address_scientific_text() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-scientific-text.xlsx"
    ));
}

#[test]
fn windows_excel_address_year_month_1900() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-year-month-1900.xlsx"
    ));
}

#[test]
fn windows_excel_address_year_month_1904() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-year-month-1904.xlsx"
    ));
}

#[test]
fn windows_excel_address_nonfinite_text_errors() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-address-nonfinite-text-errors.xlsx"
    ));
}

#[test]
fn windows_excel_db_field_selection() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-field-selection.xlsx"
    ));
}

#[test]
fn windows_excel_dget_blank() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dget-blank.xlsx"
    ));
}

#[test]
fn windows_excel_db_variance() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-variance.xlsx"
    ));
}

#[test]
fn windows_excel_normal_distribution_limits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-normal-distribution-limits.xlsx"
    ));
}

#[test]
fn windows_excel_normal_cumulative() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-normal-cumulative.xlsx"
    ));
}

#[test]
fn windows_excel_normal_inverse() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-normal-inverse.xlsx"
    ));
}

#[test]
fn windows_excel_normal_confidence() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-normal-confidence.xlsx"
    ));
}

#[test]
fn windows_excel_address_sheet_quotes() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-address-sheet-quotes.xlsx"
    ));
}

#[test]
fn windows_excel_lookup_sparse_keys() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-lookup-sparse-keys.xlsx"
    ));
}

#[test]
fn windows_excel_criteria_literals() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-literals.xlsx"
    ));
}

#[test]
fn windows_excel_criteria_wildcard_newlines() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-wildcard-newlines.xlsx"
    ));
}

#[test]
fn windows_excel_criteria_numeric_precision() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-numeric-precision.xlsx"
    ));
}

#[test]
fn windows_excel_criteria_aggregation() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-aggregation.xlsx"
    ));
}

#[test]
fn windows_excel_indirect_a1() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-indirect-a1.xlsx"
    ));
}

#[test]
fn windows_excel_indirect_r1c1() {
    compare_imported_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-indirect-r1c1.xlsx"
    ));
}

#[test]
fn windows_excel_indirect_r1c1_mixed_ranges() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-indirect-r1c1-mixed-ranges.xlsx"
    ));
}

#[test]
fn windows_excel_lookup_shapes() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-lookup-shapes.xlsx"
    ));
}

#[test]
fn windows_excel_db_criteria_shape() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-criteria-shape.xlsx"
    ));
}

#[test]
fn windows_excel_db_text_criteria() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-text-criteria.xlsx"
    ));
}

#[test]
fn windows_excel_criteria_formatted_numbers() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-formatted-numbers.xlsx"
    ));
}

#[test]
fn windows_excel_criteria_relational_types() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-relational-types.xlsx"
    ));
}

#[test]
fn windows_excel_db_criteria_columns() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-criteria-columns.xlsx"
    ));
}

#[test]
fn windows_excel_db_scalar_criteria() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-scalar-criteria.xlsx"
    ));
}

#[test]
fn windows_excel_criteria_accounting() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-criteria-accounting.xlsx"
    ));
}

#[test]
fn windows_excel_indirect_defined_names() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-indirect-defined-names.xlsx"
    ));
}

#[test]
fn indirect_reference_padding_matches_windows_excel() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-indirect-reference-padding.xlsx");
    compare_in_place_formulas(bytes, 2..=248, 2, 0);
}

#[test]
fn windows_excel_financial_growth_errors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-financial-growth-errors.xlsx"
    ));
}

#[test]
fn windows_excel_exponential_distribution() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-exponential-distribution.xlsx"
    ));
}

#[test]
fn windows_excel_fisher_transform() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-fisher-transform.xlsx"
    ));
}

#[test]
fn windows_excel_matrix_error_order() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-matrix-error-order.xlsx"
    ));
}

#[test]
fn windows_excel_bitwise_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bitwise-operands.xlsx"
    ));
}

#[test]
fn windows_excel_bitwise_shifts() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bitwise-shifts.xlsx"
    ));
}

#[test]
fn windows_excel_bitwise_shift_errors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bitwise-shift-errors.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_edges() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-edges.xlsx"
    ));
}

#[test]
fn windows_excel_subtotal_references() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-subtotal-references.xlsx"
    ));
}

#[test]
fn windows_excel_aggregate_references() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-aggregate-references.xlsx"
    ));
}

#[test]
fn windows_excel_filtered_aggregate_references() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-filtered-aggregate-references.xlsx"
    ));
}

#[test]
fn windows_excel_aggregate_ranks() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-aggregate-ranks.xlsx"
    ));
}

#[test]
fn windows_excel_matrix_arithmetic() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-matrix-arithmetic.xlsx"
    ));
}

#[test]
fn windows_excel_matrix_pivot_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-matrix-pivot-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-operands.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_text() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-text.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_zero_prefix() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-zero-prefix.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_width() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-width.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_width_controls() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-width-controls.xlsx"
    ));
}

#[test]
fn windows_excel_base_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-base-operands.xlsx"
    ));
}

#[test]
fn windows_excel_base_digit_coercion() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-base-digit-coercion.xlsx"
    ));
}

#[test]
fn windows_excel_base_numeric_formats() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-base-numeric-formats.xlsx"
    ));
}

#[test]
fn windows_excel_subtotal_filtered_rows() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-subtotal-filtered-rows.xlsx"
    ));
}

#[test]
fn windows_excel_subtotal_manual_rows() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-subtotal-manual-rows.xlsx"
    ));
}

#[test]
fn windows_excel_subtotal_filtered_table() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-subtotal-filtered-table.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_central() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-central.xlsx"
    ));
}

#[test]
fn windows_excel_base_temporal() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-base-temporal.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_clock_limits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-clock-limits.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_clock_carry() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-clock-carry.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-1904.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-operands.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_precision() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-precision.xlsx"
    ));
}

#[test]
fn windows_excel_subtotal_matching_filter() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-subtotal-matching-filter.xlsx"
    ));
}

#[test]
fn windows_excel_binomial_trial_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binomial-trial-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_binomial_large_trials() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binomial-large-trials.xlsx"
    ));
}

#[test]
fn windows_excel_matrix_singletons() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-matrix-singletons.xlsx"
    ));
}

#[test]
fn windows_excel_matrix_composition() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-matrix-composition.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_number_text() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-number-text.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_number_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-number-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_scientific_thresholds() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-scientific-thresholds.xlsx"
    ));
}

#[test]
fn windows_excel_sorted_subtotal() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sorted-subtotal.xlsx"
    ));
}

#[test]
fn windows_excel_binomial_numeric_trials() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binomial-numeric-trials.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_numeric_text() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-numeric-text.xlsx"
    ));
}

#[test]
fn windows_excel_sumproduct_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sumproduct-operands.xlsx"
    ));
}

#[test]
fn windows_excel_sumproduct_arithmetic() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sumproduct-arithmetic.xlsx"
    ));
}

#[test]
fn windows_excel_sumproduct_errors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sumproduct-errors.xlsx"
    ));
}

#[test]
fn windows_excel_complex_operand_types() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-operand-types.xlsx"
    ));
}

#[test]
fn windows_excel_sum_pairs_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sum-pairs-operands.xlsx"
    ));
}

#[test]
fn windows_excel_sum_pairs_shapes() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sum-pairs-shapes.xlsx"
    ));
}

#[test]
fn windows_excel_sum_pairs_errors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sum-pairs-errors.xlsx"
    ));
}

#[test]
fn windows_excel_sum_pairs_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sum-pairs-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_gcd_lcm_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gcd-lcm-operands.xlsx"
    ));
}

#[test]
fn windows_excel_gcd_lcm_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gcd-lcm-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_complex_stable_arithmetic() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-stable-arithmetic.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_skewed() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-skewed.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_wide_counts() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-wide-counts.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_wide_mass() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-wide-mass.xlsx"
    ));
}

#[test]
fn windows_excel_complex_grammar() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-grammar.xlsx"
    ));
}

#[test]
fn windows_excel_complex_grammar_edges() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-grammar-edges.xlsx"
    ));
}

#[test]
fn windows_excel_complex_notation() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-notation.xlsx"
    ));
}

#[test]
fn windows_excel_complex_polar_underflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-polar-underflow.xlsx"
    ));
}

#[test]
fn windows_excel_complex_polar_axes() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-polar-axes.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_wide_cdf() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-wide-cdf.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_first_mass_dependents() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-first-mass-dependents.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_first_probability() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-first-probability.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_general_underflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-general-underflow.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_wide_underflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-wide-underflow.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_wide_density() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-wide-density.xlsx"
    ));
}

#[test]
fn windows_excel_negative_binomial_wide_balanced() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-negative-binomial-wide-balanced.xlsx"
    ));
}

#[test]
fn windows_excel_gcd_lcm_exact_threshold() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gcd-lcm-exact-threshold.xlsx"
    ));
}

#[test]
fn windows_excel_if_legacy_array_modes() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-if-legacy-array-modes.xlsx");
    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel IF capture");
    let expected: Vec<_> = (2..=18)
        .map(|row| workbook.cell("Cases", &format!("B{row}")).unwrap())
        .collect();
    let summary = workbook
        .recalculate()
        .expect("recalculate each formula mode");
    assert!(summary.skipped.is_empty(), "{:?}", summary.skipped);
    assert_eq!(summary.refreshed + summary.unchanged, expected.len());
    compare_exported_formula_results(&workbook, &expected, 'B', RELATIVE_NUMBER_TOLERANCE, |_| {
        0.0
    });

    let array_formula = &expected[1];
    workbook
        .set(
            "Cases",
            "C2",
            CellInput::Formula(array_formula.formula.clone().unwrap()),
        )
        .expect("author the array calculation");
    compare_exported_formula_results(
        &workbook,
        std::slice::from_ref(array_formula),
        'C',
        RELATIVE_NUMBER_TOLERANCE,
        |_| 0.0,
    );
    let mut reopened = HeadlessWorkbook::open(&workbook.export_bytes().unwrap()).unwrap();
    reopened
        .recalculate()
        .expect("recalculate authored formula from its saved mode");
    assert_eq!(
        reopened.cell("Cases", "C2").unwrap().number,
        array_formula.number
    );
}

#[test]
fn windows_excel_complex_quadrant_rounding() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-complex-quadrant-rounding.xlsx"
    ));
}

#[test]
fn windows_excel_trig_quadrant_neighbors() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trig-quadrant-neighbors.xlsx"
    ));
}

#[test]
fn windows_excel_trig_reduction_range() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trig-reduction-range.xlsx"
    ));
}

#[test]
fn windows_excel_hyperbolic() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-hyperbolic.xlsx"
    ));
}

#[test]
fn windows_excel_hyperbolic_limits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-hyperbolic-limits.xlsx"
    ));
}

#[test]
fn windows_excel_stat_a_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-stat-a-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_avedev_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-avedev-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_inverse_circular_sweep() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-inverse-circular-sweep.xlsx"
    ));
}

#[test]
fn windows_excel_inverse_circular_holdout() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-inverse-circular-holdout.xlsx"
    ));
}

#[test]
fn windows_excel_inverse_hyperbolic() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-inverse-hyperbolic.xlsx"
    ));
}

#[test]
fn windows_excel_asinh_midpoints() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-asinh-midpoints.xlsx"
    ));
}

#[test]
fn windows_excel_underflow_f_distribution() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-underflow-f-distribution.xlsx"
    ));
}

#[test]
fn windows_excel_underflow_arithmetic() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-underflow-arithmetic.xlsx"
    ));
}

#[test]
fn windows_excel_f_density_underflow_bracket() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-f-density-underflow-bracket.xlsx"
    ));
}

#[test]
fn windows_excel_isref_operands() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-isref-operands.xlsx"
    ));
}

#[test]
fn windows_excel_formula_info_reference_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-formula-info-reference-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_type_values() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-type-values.xlsx"
    ));
}

#[test]
fn windows_excel_sln_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sln-operands.xlsx"
    ));
}

#[test]
fn windows_excel_syd_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-syd-operands.xlsx"
    ));
}

#[test]
fn windows_excel_amorlinc_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amorlinc-operands.xlsx"
    ));
}

#[test]
fn windows_excel_amordegrc_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amordegrc-operands.xlsx"
    ));
}

#[test]
fn windows_excel_amordegrc_life_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amordegrc-life-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_intercept_rounding() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-intercept-rounding.xlsx"
    ));
}

#[test]
fn windows_excel_paired_scalar_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-paired-scalar-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_reference_dimensions() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-reference-dimensions.xlsx"
    ));
}

#[test]
fn windows_excel_amor_calendar_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-calendar-1904.xlsx"
    ));
}

#[test]
fn windows_excel_reference_axis_vectors() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-reference-axis-vectors.xlsx");
    compare_imported_formulas(bytes);

    let mut workbook = HeadlessWorkbook::open(bytes).unwrap();
    workbook
        .set_cells(
            "Cases",
            &[
                ("D2".to_string(), CellInput::Formula("=ROW(Z2:Z4)".into())),
                (
                    "E2".to_string(),
                    CellInput::Formula("=COLUMN(Z2:AB2)".into()),
                ),
            ],
        )
        .unwrap();
    let reopened = HeadlessWorkbook::open(&workbook.export_bytes().unwrap()).unwrap();
    for book in [&workbook, &reopened] {
        for (cell, coordinate) in [
            ("D2", 2.0),
            ("D3", 3.0),
            ("D4", 4.0),
            ("E2", 26.0),
            ("F2", 27.0),
            ("G2", 28.0),
        ] {
            assert_eq!(book.cell("Cases", cell).unwrap().number, Some(coordinate));
        }
    }
}

#[test]
fn windows_excel_reference_axis_legacy() {
    compare_imported_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reference-axis-legacy.xlsx"
    ));
}

#[test]
fn windows_excel_amor_date_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-date-operands.xlsx"
    ));
}

#[test]
fn windows_excel_amor_early_calendar() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-early-calendar.xlsx"
    ));
}

#[test]
fn windows_excel_amor_max_bracket_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-max-bracket-1904.xlsx"
    ));
}

#[test]
fn windows_excel_amor_max_calendar_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-max-calendar-1900.xlsx"
    ));
}

#[test]
fn windows_excel_amor_max_calendar_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-max-calendar-1904.xlsx"
    ));
}

#[test]
fn windows_excel_amor_max_offset_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-max-offset-1904.xlsx"
    ));
}

#[test]
fn windows_excel_amor_modern_calendar_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amor-modern-calendar-1904.xlsx"
    ));
}

#[test]
fn windows_excel_amordegrc_calendar() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amordegrc-calendar.xlsx"
    ));
}

#[test]
fn windows_excel_amorlinc_calendar() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-amorlinc-calendar.xlsx"
    ));
}

#[test]
fn windows_excel_reference_axis_cse() {
    compare_imported_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reference-axis-cse.xlsx"
    ));
}

#[test]
fn windows_excel_standardize() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-standardize.xlsx"
    ));
}

#[test]
fn windows_excel_standardize_array() {
    let bytes = include_bytes!("../../../public/fixtures/windows-excel-standardize-array.xlsx");
    compare_in_place_formulas(bytes, 2..=9, 0, 8);
}

#[test]
fn windows_excel_dollarde_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dollarde-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_dollarfr_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dollarfr-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_fixed_arguments_and_rounding() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-fixed-arguments-and-rounding.xlsx"
    ));
}

#[test]
fn windows_excel_fixed_array_defaults() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-fixed-array-defaults.xlsx"
    ));
}

#[test]
fn windows_excel_geometric_harmonic_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-geometric-harmonic-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_geometric_harmonic_magnitudes_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-geometric-harmonic-magnitudes.xlsx"
    ));
}

#[test]
fn windows_excel_geometric_mean_binary_holdout_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-geometric-mean-binary-holdout.xlsx"
    ));
}

#[test]
fn windows_excel_harmonic_mean_boundaries_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-harmonic-mean-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_geometric_harmonic_tiny_threshold_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-geometric-harmonic-tiny-threshold.xlsx"
    ));
}

#[test]
fn windows_excel_geometric_mean_tiny_pairs_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-geometric-mean-tiny-pairs.xlsx"
    ));
}

#[test]
fn windows_excel_rept_count_boundaries() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-rept-count-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_unicode_clean_controls() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-clean-controls.xlsx"
    ));
}

#[test]
fn windows_excel_unicode_trim_spaces() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-trim-spaces.xlsx"
    ));
}

#[test]
fn windows_excel_unicode_trim_mixed() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-trim-mixed.xlsx"
    ));
}

#[test]
fn windows_excel_unicode_proper_boundaries() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-proper-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_unicode_proper_alpha_marks() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-proper-alpha-marks.xlsx"
    ));
}

#[test]
fn windows_excel_disc_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-disc-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_intrate_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-intrate-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_pricedisc_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pricedisc-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_pricemat_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-pricemat-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_received_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-received-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_security_date_text_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-security-date-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_security_date_text_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-security-date-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_yielddisc_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yielddisc-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_yieldmat_stable_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yieldmat-stable-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_mean_extreme_holdout_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-mean-extreme-holdout.xlsx"
    ));
}

#[test]
fn windows_excel_disc_epoch_edge_1904_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-disc-epoch-edge-1904.xlsx"
    ));
}

#[test]
fn windows_excel_disc_epoch_edge_1900_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-disc-epoch-edge-1900.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_moments_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-moments-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_moments_direct_errors_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-moments-direct-errors.xlsx"
    ));
}

#[test]
fn windows_excel_devsq_precision_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-devsq-precision.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_moments_underflow_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-moments-underflow.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_moments_overflow_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-moments-overflow.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_moments_variance_holdout_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-moments-variance-holdout.xlsx"
    ));
}

#[test]
fn r20_replace_boundaries_match_windows_excel() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-r20-replace-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_reciprocal_trig_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reciprocal-trig-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_reciprocal_trig_nested_limits() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-reciprocal-trig-nested-limits.xlsx"
    ));
}

#[test]
fn windows_excel_trig_output_underflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trig-output-underflow.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_index_epsilon_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-index-epsilon.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_index_thresholds_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-index-thresholds.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_indices_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-indices.xlsx"
    ));
}

#[test]
fn legacy_lookup_formatted_indices_match_windows_excel() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-formatted-indices.xlsx"
    ));
}

#[test]
fn windows_excel_unary_coercion_arrays() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-coercion-arrays.xlsx"
    ));
}

#[test]
fn windows_excel_unary_finite_number_text() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-finite-number-text.xlsx"
    ));
}

#[test]
fn r20_replace_formatted_positions_match_windows_excel() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-r20-replace-formatted-positions.xlsx"
    ));
}

#[test]
fn r20_replacement_formatted_controls_match_windows_excel() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-r20-replacement-formatted-controls.xlsx"
    ));
}

#[test]
fn r20_substitute_boundaries_match_windows_excel() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-r20-substitute-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_lookup_scalar_arguments_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-lookup-scalar-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_lookup_result_projection_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-lookup-result-projection.xlsx"
    ));
}

#[test]
fn windows_excel_lookup_result_grid_edge_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-lookup-result-grid-edge.xlsx"
    ));
}

#[test]
fn windows_excel_text_slicing_position_arguments_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-slicing-position-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_mid_index_integer_boundaries_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-mid-index-integer-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_text_slicing_supplementary_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-slicing-supplementary.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_key_types_matches() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-key-types.xlsx"
    ));
}

#[test]
fn round_decimal_text_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-round-decimal-text.xlsx"
    ));
}

#[test]
fn windows_excel_division_argument_types_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-division-argument-types.xlsx"
    ));
}

#[test]
fn windows_excel_division_finite_limits_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-division-finite-limits.xlsx"
    ));
}

#[test]
fn windows_excel_division_errors_and_arrays_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-division-errors-and-arrays.xlsx"
    ));
}

#[test]
fn windows_excel_mod_canonical_remainders_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-mod-canonical-remainders.xlsx"
    ));
}

#[test]
fn windows_excel_correlation_variance_bounds() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-correlation-variance-bounds.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_rounding_subnormal_nested_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-rounding-subnormal-nested.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_rounding_underflow_transition_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-rounding-underflow-transition.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_target_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-target-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_target_coercion() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-target-coercion.xlsx"
    ));
}

#[test]
fn windows_excel_numeric_arguments_slash_date_fallback() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numeric-arguments-slash-date-fallback.xlsx"
    ));
}

#[test]
fn index_position_text_matches_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-index-position-text.xlsx"
    ));
}

#[test]
fn logarithm_formatted_arguments_match_windows_excel() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-logarithm-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_arithmetic_formatted_operands_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-arithmetic-formatted-operands.xlsx"
    ));
}

#[test]
fn windows_excel_power_formatted_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-power-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_text_search_formatted_start() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-search-formatted-start.xlsx"
    ));
}

#[test]
fn windows_excel_product_sumsq_argument_types_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-product-sumsq-argument-types.xlsx"
    ));
}

#[test]
fn windows_excel_product_sumsq_reference_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-product-sumsq-reference-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_compounding_operand_types_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-compounding-operand-types.xlsx"
    ));
}

#[test]
fn windows_excel_effect_period_power_boundary_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-effect-period-power-boundary.xlsx"
    ));
}

#[test]
fn windows_excel_growth_argument_types_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-growth-argument-types.xlsx"
    ));
}

#[test]
fn windows_excel_growth_underflow_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-growth-underflow.xlsx"
    ));
}

#[test]
fn windows_excel_character_code_formatted_number() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-character-code-formatted-number.xlsx"
    ));
}

#[test]
fn windows_excel_information_predicate_unions() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-information-predicate-unions.xlsx"
    ));
}

#[test]
fn windows_excel_rounding_multiple_formatted_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-rounding-multiple-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_rounding_precise_boundaries_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-rounding-precise-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_rounding_legacy_multiple_boundaries_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-rounding-legacy-multiple-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_financial_arithmetic_order_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-financial-arithmetic-order.xlsx"
    ));
}

#[test]
fn windows_excel_ispmt_argument_types_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-ispmt-argument-types.xlsx"
    ));
}

#[test]
fn windows_excel_ispmt_underflow_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-ispmt-underflow.xlsx"
    ));
}

#[test]
fn text_number_reference_arguments_match_windows_excel() {
    let bytes = include_bytes!(
        "../../../public/fixtures/windows-excel-text-number-reference-arguments-cse.xlsx"
    );
    compare_in_place_formulas(bytes, 2..=135, 5, 134);
}

#[test]
fn windows_excel_dbcs_search_byte_start() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-search-byte-start.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_search_supplementary_positions() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-search-supplementary-positions.xlsx"
    ));
}

#[test]
fn windows_excel_rounding_modern_multiple_boundaries_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-rounding-modern-multiple-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_power_observed_underflow_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-power-observed-underflow.xlsx"
    ));
}

#[test]
fn windows_excel_combinatorial_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-combinatorial-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_factorial_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-factorial-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_searchb_single_byte_wildcard() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-searchb-single-byte-wildcard.xlsx"
    ));
}

#[test]
fn windows_excel_formatted_clocks_trailing_colon() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-formatted-clocks-trailing-colon.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_slice_byte_boundaries() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-slice-byte-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_loan_payment_formatted_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-loan-payment-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_loan_value_formatted_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-loan-value-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_cumulative_loan_formatted_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-cumulative-loan-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_slice_formatted_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-slice-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_slice_integer_limits() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-slice-integer-limits.xlsx"
    ));
}

#[test]
fn windows_excel_angular_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-angular-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_replaceb_split_byte_boundaries() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-replaceb-split-byte-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_principal_compounding_order_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-principal-compounding-order.xlsx"
    ));
}

#[test]
fn windows_excel_atan2_underflow_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-atan2-underflow-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_normal_distribution_formatted_arguments_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-normal-distribution-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_gcd_lcm_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gcd-lcm-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_formatted_clock_overflow() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-formatted-clock-overflow.xlsx"
    ));
}

#[test]
fn windows_excel_quantile_probability_boundaries_matches() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-quantile-probability-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_radix_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_searchb_two_byte_literal_wildcard() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-searchb-two-byte-literal-wildcard.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_rounding_clock_fractions() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-rounding-clock-fractions.xlsx"
    ));
}

#[test]
fn windows_excel_error_function_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-error-function-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_base_zero_padding() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-base-zero-padding.xlsx"
    ));
}

#[test]
fn windows_excel_engineering_comparison_formatted_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-engineering-comparison-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_rept_formatted_count() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-rept-formatted-count.xlsx"
    ));
}

#[test]
fn windows_excel_sln_syd_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sln-syd-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_bessel_formatted_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-bessel-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_fixed_dollar_formatted_arguments() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-fixed-dollar-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_error_function_underflow_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-error-function-underflow-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_db_ddb_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-ddb-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_npv_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-npv-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_xnpv_mirr_rate_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-xnpv-mirr-rate-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_db_fractional_period_bounds() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-db-fractional-period-bounds.xlsx"
    ));
}

#[test]
fn windows_excel_ddb_direct_depreciation() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-ddb-direct-depreciation.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_distributions_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-distributions-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_unary_math_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-math-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_trigonometry_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trigonometry-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_text_formatted_value() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-formatted-value.xlsx"
    ));
}

#[test]
fn windows_excel_db_ddb_underflow_boundaries() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-db-ddb-underflow-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_beta_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_beta_wide_intervals() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-wide-intervals.xlsx"
    ));
}

#[test]
fn windows_excel_unichar_noncharacters() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-unichar-noncharacters.xlsx"
    ));
}

#[test]
fn windows_excel_concatenate_length_limit() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-concatenate-length-limit.xlsx"
    ));
}

#[test]
fn windows_excel_vdb_fractional_salvage_bounds() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-vdb-fractional-salvage-bounds.xlsx"
    ));
}

#[test]
fn windows_excel_vdb_subannual_life() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-vdb-subannual-life.xlsx"
    ));
}

#[test]
fn windows_excel_vdb_terminal_switch() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-vdb-terminal-switch.xlsx"
    ));
}

#[test]
fn windows_excel_vdb_straight_line_span() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-vdb-straight-line-span.xlsx"
    ));
}

#[test]
fn windows_excel_vdb_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-vdb-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_student_inverse_tiny_probabilities() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-student-inverse-tiny-probabilities.xlsx"
    ));
}

#[test]
fn windows_excel_sln_syd_underflow_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sln-syd-underflow-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_prefix_percent_text() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-prefix-percent-text.xlsx"
    ));
}

#[test]
fn windows_excel_text_unquoted_literals() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-unquoted-literals.xlsx"
    ));
}

#[test]
fn windows_excel_fisher_student_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-fisher-student-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_student_density_truncated_degrees() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-student-density-truncated-degrees.xlsx"
    ));
}

#[test]
fn windows_excel_student_density_large_degrees() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-student-density-large-degrees.xlsx"
    ));
}

#[test]
fn windows_excel_trimmean_prob_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean-prob-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_aggregate_subtotal_formatted_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-aggregate-subtotal-formatted-operands.xlsx"
    ));
}

#[test]
fn windows_excel_order_statistics_formatted_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-order-statistics-formatted-operands.xlsx"
    ));
}

#[test]
fn windows_excel_text_bracketed_currency() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-bracketed-currency.xlsx"
    ));
}

#[test]
fn windows_excel_text_bracketed_currency_fractions() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-bracketed-currency-fractions.xlsx"
    ));
}

#[test]
fn windows_excel_text_fraction_literals() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-fraction-literals.xlsx"
    ));
}

#[test]
fn windows_excel_text_accounting_currency_fractions() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-accounting-currency-fractions.xlsx"
    ));
}

#[test]
fn windows_excel_text_conditional_negative_sections() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-text-conditional-negative-sections.xlsx"
    ));
}

#[test]
fn windows_excel_gauss_phi_native_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gauss-phi-native-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_interpolation_boundaries() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-interpolation-boundaries.xlsx"
    ));
}

#[test]
fn windows_excel_accrued_interest_number_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrued-interest-number-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_t_test_formatted_operands() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-t-test-formatted-operands.xlsx"
    ));
}

#[test]
fn windows_excel_bahttext_formatted_rounding() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bahttext-formatted-rounding.xlsx"
    ));
}

#[test]
fn windows_excel_randbetween_bounds() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-randbetween-bounds.xlsx"
    ));
}

#[test]
fn windows_excel_bahttext_full_magnitude() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bahttext-full-magnitude.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_formatted_options() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-formatted-options.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_localized_arguments_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-localized-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_localized_arguments_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-localized-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_season_length() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-season-length.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_confidence_window() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-confidence-window.xlsx"
    ));
}

#[test]
fn windows_excel_numberstring_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numberstring-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_datestring_epoch_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datestring-epoch-1900.xlsx"
    ));
}

#[test]
fn windows_excel_datestring_epoch_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datestring-epoch-1904.xlsx"
    ));
}

#[test]
fn windows_excel_numberstring_large_magnitudes() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numberstring-large-magnitudes.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_monthly_confidence_window() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-monthly-confidence-window.xlsx"
    ));
}

#[test]
fn windows_excel_numberstring_decimal_precision() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numberstring-decimal-precision.xlsx"
    ));
}

#[test]
fn windows_excel_phonetic_source_cells() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-phonetic-source-cells.xlsx"
    ));
}

#[test]
fn windows_excel_datestring_formatted_text_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datestring-formatted-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_datestring_formatted_text_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datestring-formatted-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_phonetic_reference_errors() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-phonetic-reference-errors.xlsx"
    ));
}

#[test]
fn windows_excel_datestring_era_text_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datestring-era-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_datestring_era_text_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datestring-era-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_multimonth_confidence_window() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-multimonth-confidence-window.xlsx"
    ));
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-multimonth-confidence-window-1904.xlsx"
    ));
}

#[test]
fn windows_excel_parity_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-parity-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_week_formatted_arguments_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-week-formatted-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_week_formatted_arguments_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-week-formatted-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_confidence_window_1904() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-confidence-window-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_confidence_window() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-confidence-window.xlsx"
    ));
}

#[test]
fn windows_excel_seriessum_formatted_arguments() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-seriessum-formatted-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_days360_formatted_arguments_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days360-formatted-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_days360_formatted_arguments_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days360-formatted-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_weekday_midnight_rounding_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weekday-midnight-rounding-1900.xlsx"
    ));
}

#[test]
fn windows_excel_weekday_midnight_rounding_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weekday-midnight-rounding-1904.xlsx"
    ));
}

#[test]
fn windows_excel_date_parts_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-parts-1900.xlsx"
    ));
}

#[test]
fn windows_excel_date_parts_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-parts-1904.xlsx"
    ));
}

#[test]
fn windows_excel_weeknum_logical_arguments_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weeknum-logical-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_weeknum_logical_arguments_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weeknum-logical-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_sparse_calendar_timeline_1904() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-sparse-calendar-timeline-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_sparse_calendar_timeline() {
    compare_formulas_exactly(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-sparse-calendar-timeline.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_calendar_spacing_ties_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-calendar-spacing-ties-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_calendar_spacing_ties_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-calendar-spacing-ties-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_numeric_observations() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-numeric-observations.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_monthly_step_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-monthly-step-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_monthly_step_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-monthly-step-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_even_target_boundaries_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-even-target-boundaries-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_even_target_boundaries_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-even-target-boundaries-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_short_month_anchors_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-short-month-anchors-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_short_month_anchors_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-short-month-anchors-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_monthly_step_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-monthly-step-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_monthly_step_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-monthly-step-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_monthly_projection_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-monthly-projection-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_monthly_projection_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-monthly-projection-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_monthly_day_shift_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-monthly-day-shift-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_monthly_day_shift_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-monthly-day-shift-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_aligned_31_day_timeline_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-aligned-31-day-timeline-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_aligned_31_day_timeline_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-aligned-31-day-timeline-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_bimonthly_step_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-bimonthly-step-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_bimonthly_step_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-bimonthly-step-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_multi_month_step_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-multi-month-step-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_dense_multi_month_step_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-dense-multi-month-step-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_clamped_monthly_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-clamped-monthly-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_clamped_monthly_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-clamped-monthly-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_multi_month_step_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-multi-month-step-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_gapped_multi_month_step_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-gapped-multi-month-step-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_tied_even_step_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-tied-even-step-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_tied_even_step_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-tied-even-step-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_affine_seasonal_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-affine-seasonal-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_affine_seasonal_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-affine-seasonal-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_exact_linear_weights_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-exact-linear-weights-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_exact_linear_weights_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-exact-linear-weights-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_ets_sparse_even_timeline() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-ets-sparse-even-timeline.xlsx"
    ));
}

#[test]
fn windows_excel_weeknum_text_origin_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weeknum-text-origin-1900.xlsx"
    ));
}

#[test]
fn windows_excel_weeknum_text_origin_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-weeknum-text-origin-1904.xlsx"
    ));
}

#[test]
fn windows_excel_time_formatted_components_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-formatted-components-1900.xlsx"
    ));
}

#[test]
fn windows_excel_time_formatted_components_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-formatted-components-1904.xlsx"
    ));
}

#[test]
fn windows_excel_date_formatted_components_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-formatted-components-1900.xlsx"
    ));
}

#[test]
fn windows_excel_date_formatted_components_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-formatted-components-1904.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_formatted_numbers_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-formatted-numbers-1900.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_formatted_numbers_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-formatted-numbers-1904.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_serial_ceiling_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-serial-ceiling-1900.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_serial_ceiling_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-serial-ceiling-1904.xlsx"
    ));
}

#[test]
fn windows_excel_days360_midnight_bounds_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days360-midnight-bounds-1900.xlsx"
    ));
}

#[test]
fn windows_excel_days360_midnight_bounds_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-days360-midnight-bounds-1904.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_formatted_reference_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-formatted-reference-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_yearfrac_formatted_reference_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-yearfrac-formatted-reference-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_clock_syntax_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-clock-syntax-1900.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_clock_syntax_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-clock-syntax-1904.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_dated_clock_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-dated-clock-1900.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_dated_clock_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-dated-clock-1904.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_singleton_shapes_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-singleton-shapes-1900.xlsx"
    ));
}

#[test]
fn windows_excel_time_parts_singleton_shapes_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-time-parts-singleton-shapes-1904.xlsx"
    ));
}

#[test]
fn windows_excel_calendar_singleton_references_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-calendar-singleton-references-1900.xlsx"
    ));
}

#[test]
fn windows_excel_calendar_singleton_references_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-calendar-singleton-references-1904.xlsx"
    ));
}

#[test]
fn windows_excel_value_clock_milliseconds_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-value-clock-milliseconds-1900.xlsx"
    ));
}

#[test]
fn windows_excel_value_clock_milliseconds_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-value-clock-milliseconds-1904.xlsx"
    ));
}

#[test]
fn windows_excel_datevalue_clock_and_partial_date_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datevalue-clock-and-partial-date-1900.xlsx"
    ));
}

#[test]
fn windows_excel_datevalue_clock_and_partial_date_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datevalue-clock-and-partial-date-1904.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_singleton_references_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-singleton-references-1900.xlsx"
    ));
}

#[test]
fn windows_excel_conversion_singleton_references_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-conversion-singleton-references-1904.xlsx"
    ));
}

#[test]
fn windows_excel_convert_formatted_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-convert-formatted-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_convert_formatted_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-convert-formatted-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrintm_settlement_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrintm-settlement-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrintm_settlement_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrintm-settlement-1904.xlsx"
    ));
}

#[test]
fn windows_excel_offset_localized_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-offset-localized-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_offset_localized_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-offset-localized-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrintm_date_origin_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrintm-date-origin-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrintm_date_origin_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrintm-date-origin-1904.xlsx"
    ));
}

#[test]
fn windows_excel_trimmean_scalar_formatted_data_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean-scalar-formatted-data-1900.xlsx"
    ));
}

#[test]
fn windows_excel_trimmean_scalar_formatted_data_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean-scalar-formatted-data-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_calc_method_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-calc-method-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_calc_method_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-calc-method-1904.xlsx"
    ));
}

#[test]
fn windows_excel_indirect_reference_arguments_cse() {
    let bytes = include_bytes!(
        "../../../public/fixtures/windows-excel-indirect-reference-arguments-cse.xlsx"
    );
    compare_in_place_formulas(bytes, 2..=126, 5, 125);
}

#[test]
fn windows_excel_indirect_reference_arguments() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-indirect-reference-arguments.xlsx"
    ));
}

#[test]
fn windows_excel_trimmean_cutoff_ties() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean-cutoff-ties.xlsx"
    ));
}

#[test]
fn windows_excel_trimmean_range_sum_order() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean-range-sum-order.xlsx"
    ));
}

#[test]
fn windows_excel_trimmean_untrimmed_order() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-trimmean-untrimmed-order.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_date_origin_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-date-origin-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_date_origin_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-date-origin-1904.xlsx"
    ));
}

#[test]
fn windows_excel_sheet_argument_kinds() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sheet-argument-kinds.xlsx"
    ));
}

#[test]
fn windows_excel_signed_date_components_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-signed-date-components-1900.xlsx"
    ));
}

#[test]
fn windows_excel_signed_date_components_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-signed-date-components-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_next_coupon_limit_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-next-coupon-limit-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_next_coupon_limit_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-next-coupon-limit-1904.xlsx"
    ));
}

#[test]
fn windows_excel_bit_formatted_text_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bit-formatted-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_bit_formatted_text_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-bit-formatted-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_actual360_stub_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-actual360-stub-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_actual360_stub_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-actual360-stub-1904.xlsx"
    ));
}

#[test]
fn windows_excel_date_delimiter_spaces_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-delimiter-spaces-1900.xlsx"
    ));
}

#[test]
fn windows_excel_date_delimiter_spaces_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-delimiter-spaces-1904.xlsx"
    ));
}

#[test]
fn windows_excel_arithmetic_localized_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-arithmetic-localized-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_arithmetic_localized_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-arithmetic-localized-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_rounding_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-rounding-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_decimal_rounding_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-decimal-rounding-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_multiple_rounding_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-multiple-rounding-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_multiple_rounding_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-multiple-rounding-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_regular_coupon_floor_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-regular-coupon-floor-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_regular_coupon_floor_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-regular-coupon-floor-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_issue_coupon_floor_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-issue-coupon-floor-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_issue_coupon_floor_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-issue-coupon-floor-1904.xlsx"
    ));
}

#[test]
fn windows_excel_binary_math_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binary-math-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_binary_math_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binary-math-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_unary_math_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-math-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_unary_math_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-math-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_combinatorial_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-combinatorial-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_combinatorial_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-combinatorial-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_actualactual_forward_epoch_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-actualactual-forward-epoch-1900.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_actualactual_forward_epoch_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-actualactual-forward-epoch-1904.xlsx"
    ));
}

#[test]
fn windows_excel_power_integer_squaring() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-power-integer-squaring.xlsx"
    ));
}

#[test]
fn windows_excel_unary_plus_array_modes() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-unary-plus-array-modes.xlsx");
    compare_in_place_formulas(bytes, 2..=34, 19, 17);
}

#[test]
fn windows_excel_unary_plus_values_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-plus-values-1900.xlsx"
    ));
}

#[test]
fn windows_excel_unary_plus_values_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-plus-values-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_1904_calendar_floor_mixed() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-1904-calendar-floor-mixed.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_1904_calendar_floor() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-1904-calendar-floor.xlsx"
    ));
}

#[test]
fn windows_excel_radix_localized_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-localized-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_radix_localized_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-radix-localized-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_gcd_lcm_localized_values_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gcd-lcm-localized-values-1900.xlsx"
    ));
}

#[test]
fn windows_excel_gcd_lcm_localized_values_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gcd-lcm-localized-values-1904.xlsx"
    ));
}

#[test]
fn windows_excel_accrint_1900_leap_day() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-accrint-1900-leap-day.xlsx"
    ));
}

#[test]
fn windows_excel_count_localized_arguments_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-count-localized-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_count_localized_arguments_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-count-localized-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_average_median_extrema_arguments_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-average-median-extrema-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_average_median_extrema_arguments_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-average-median-extrema-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_reducer_arguments_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-reducer-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_reducer_arguments_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-reducer-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_binary_operator_localized_values_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binary-operator-localized-values-1900.xlsx"
    ));
}

#[test]
fn windows_excel_binary_operator_localized_values_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-binary-operator-localized-values-1904.xlsx"
    ));
}

#[test]
fn windows_excel_unary_and_parity_localized_values_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-and-parity-localized-values-1900.xlsx"
    ));
}

#[test]
fn windows_excel_unary_and_parity_localized_values_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-unary-and-parity-localized-values-1904.xlsx"
    ));
}

#[test]
fn windows_excel_average_terminal_cancellation_holdout() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-average-terminal-cancellation-holdout.xlsx"
    ));
}

#[test]
fn windows_excel_average_terminal_cancellation() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-average-terminal-cancellation.xlsx"
    ));
}

#[test]
fn windows_excel_seriessum_localized_values_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-seriessum-localized-values-1900.xlsx"
    ));
}

#[test]
fn windows_excel_seriessum_localized_values_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-seriessum-localized-values-1904.xlsx"
    ));
}

#[test]
fn windows_excel_sum_native_arguments_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sum-native-arguments-1900.xlsx"
    ));
}

#[test]
fn windows_excel_sum_native_arguments_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-sum-native-arguments-1904.xlsx"
    ));
}

#[test]
fn windows_excel_isblank_omitted_branches() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-isblank-omitted-branches.xlsx"
    ));
}

#[test]
fn windows_excel_mixed_fraction_limits_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-mixed-fraction-limits-1900.xlsx"
    ));
}

#[test]
fn windows_excel_mixed_fraction_limits_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-mixed-fraction-limits-1904.xlsx"
    ));
}

#[test]
fn windows_excel_scientific_percent_limits_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-scientific-percent-limits-1900.xlsx"
    ));
}

#[test]
fn windows_excel_scientific_percent_limits_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-scientific-percent-limits-1904.xlsx"
    ));
}

#[test]
fn windows_excel_value_localized_text_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-value-localized-text-1900.xlsx"
    ));
}

#[test]
fn windows_excel_value_localized_text_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-value-localized-text-1904.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_transforms_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-transforms-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_transforms_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-transforms-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_financial_loans_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-financial-loans-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_financial_loans_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-financial-loans-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_selectors_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-selectors-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_statistical_selectors_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-statistical-selectors-localized-1904.xlsx"
    ));
}

#[test]
fn reauthored_legacy_lookup_selectors_keep_ordinary_formula_context() {
    use jade_xlsx_reader::CellRef;

    for bytes in [
        &include_bytes!(
            "../../../public/fixtures/windows-excel-legacy-lookup-selector-origins-1900.xlsx"
        )[..],
        &include_bytes!(
            "../../../public/fixtures/windows-excel-legacy-lookup-selector-origins-1904.xlsx"
        )[..],
    ] {
        let mut workbook = HeadlessWorkbook::open(bytes).unwrap();
        let rows = [224, 225, 228, 229];
        let edits: Vec<_> = rows
            .into_iter()
            .map(|row| {
                let formula = workbook
                    .cell("Cases", &format!("B{row}"))
                    .unwrap()
                    .formula
                    .unwrap();
                (format!("C{row}"), CellInput::Formula(formula))
            })
            .collect();
        workbook.set_cells("Cases", &edits).unwrap();
        let saved = workbook.export_bytes().unwrap();
        let reopened = HeadlessWorkbook::open(&saved).unwrap();
        for row in rows {
            let address = format!("C{row}");
            assert_eq!(reopened.cell("Cases", &address).unwrap().display, "#REF!");
            let anchor = CellRef::parse(&address).unwrap();
            assert!(
                reopened.workbook().sheets[0]
                    .array_formulas
                    .iter()
                    .all(|array| array.anchor != anchor),
                "{address} must retain the ordinary lookup context when Excel recalculates"
            );
        }
    }
}

#[test]
fn windows_excel_legacy_lookup_selector_origins_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-selector-origins-1900.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_selector_origins_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-selector-origins-1904.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_width_order_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-width-order-1900.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_width_order_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-width-order-1904.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_ascii_word_order_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-ascii-word-order-1900.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_ascii_word_order_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-ascii-word-order-1904.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_match_ascii_word_order_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-match-ascii-word-order-1900.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_match_ascii_word_order_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-match-ascii-word-order-1904.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_linear_localized_target_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-linear-localized-target-1900.xlsx"
    ));
}

#[test]
fn windows_excel_forecast_linear_localized_target_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-forecast-linear-localized-target-1904.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_flag_scalarization() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-flag-scalarization.xlsx"
    ));
}

#[test]
fn windows_excel_character_codes_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-character-codes-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_character_codes_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-character-codes-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_localized_tables_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-localized-tables-1900.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_localized_tables_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-localized-tables-1904.xlsx"
    ));
}

#[test]
fn windows_excel_legacy_lookup_key_origins() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-legacy-lookup-key-origins.xlsx"
    ));
}

#[test]
fn windows_excel_cumprinc_finite_principal() {
    let bytes =
        include_bytes!("../../../public/fixtures/windows-excel-cumprinc-finite-principal.xlsx");
    // Discounting up to 120 periods compounds differences in logarithm and
    // exponential rounding. A relative bound still checks tiny principal values.
    let relative_tolerance = 256.0 * f64::EPSILON;
    compare_formulas_with_number_tolerances(bytes, false, relative_tolerance, |_| 0.0);
    compare_imported_formulas_with_relative_tolerance(bytes, relative_tolerance);
}

#[test]
fn windows_excel_continuous_distributions_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-continuous-distributions-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_continuous_distributions_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-continuous-distributions-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_long_period_payment() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-period-payment.xlsx"
    ));
}

#[test]
fn windows_excel_zero_present_value_payment_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-zero-present-value-payment-1900.xlsx"
    ));
}

#[test]
fn windows_excel_zero_present_value_payment_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-zero-present-value-payment-1904.xlsx"
    ));
}

#[test]
fn windows_excel_long_zero_present_value_interest_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-zero-present-value-interest-1900.xlsx"
    ));
}

#[test]
fn windows_excel_long_zero_present_value_interest_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-zero-present-value-interest-1904.xlsx"
    ));
}

#[test]
fn windows_excel_long_zero_present_value_interest_due_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-zero-present-value-interest-due-1900.xlsx"
    ));
}

#[test]
fn windows_excel_long_zero_present_value_interest_due_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-zero-present-value-interest-due-1904.xlsx"
    ));
}

#[test]
fn windows_excel_tail_distributions_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-tail-distributions-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_tail_distributions_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-tail-distributions-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_dollar_fractions_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dollar-fractions-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_dollar_fractions_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dollar-fractions-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_text_operations_localized_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-operations-localized-1900.xlsx"
    ));
}

#[test]
fn windows_excel_text_operations_localized_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-operations-localized-1904.xlsx"
    ));
}

#[test]
fn windows_excel_beta_inv_reflected_integer_shape_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-inv-reflected-integer-shape-1900.xlsx"
    ));
}

#[test]
fn windows_excel_beta_inv_reflected_integer_shape_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-beta-inv-reflected-integer-shape-1904.xlsx"
    ));
}

#[test]
fn windows_excel_t_inverse_reflected_probability_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-t-inverse-reflected-probability-1900.xlsx"
    ));
}

#[test]
fn windows_excel_t_inverse_reflected_probability_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-t-inverse-reflected-probability-1904.xlsx"
    ));
}

#[test]
fn windows_excel_gamma_large_integer_quantile_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gamma-large-integer-quantile-1900.xlsx"
    ));
}

#[test]
fn windows_excel_gamma_large_integer_quantile_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-gamma-large-integer-quantile-1904.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_array_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-array-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_array_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-array-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_long_interest_nonzero_present_value_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-interest-nonzero-present-value-1900.xlsx"
    ));
}

#[test]
fn windows_excel_long_interest_nonzero_present_value_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-interest-nonzero-present-value-1904.xlsx"
    ));
}

#[test]
fn windows_excel_more_unary_math_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-more-unary-math-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_more_unary_math_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-more-unary-math-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_long_interest_subnormal_discount_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-interest-subnormal-discount-1900.xlsx"
    ));
}

#[test]
fn windows_excel_long_interest_subnormal_discount_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-long-interest-subnormal-discount-1904.xlsx"
    ));
}

#[test]
fn windows_excel_numbervalue_fallback_arrays_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numbervalue-fallback-arrays-1900.xlsx"
    ));
}

#[test]
fn windows_excel_numbervalue_fallback_arrays_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numbervalue-fallback-arrays-1904.xlsx"
    ));
}

fn compare_formulas(bytes: &[u8]) {
    compare_formulas_with_tolerance(bytes, false, |_| 0.0);
}

fn compare_formulas_with_tolerance(
    bytes: &[u8],
    legacy_surrogate_display: bool,
    absolute_tolerance: impl Fn(&str) -> f64,
) {
    compare_formulas_with_number_tolerances(
        bytes,
        legacy_surrogate_display,
        RELATIVE_NUMBER_TOLERANCE,
        absolute_tolerance,
    );
}

fn compare_formulas_exactly(bytes: &[u8]) {
    compare_formulas_with_number_tolerances(bytes, false, 0.0, |_| 0.0);
}

fn compare_formulas_with_number_tolerances(
    bytes: &[u8],
    legacy_surrogate_display: bool,
    relative_tolerance: f64,
    absolute_tolerance: impl Fn(&str) -> f64,
) {
    const SHEET: &str = "Cases";
    let mut workbook = HeadlessWorkbook::open(bytes).expect("open Excel capture");
    let compatibility_version = workbook.workbook().compatibility_version;
    let rows = workbook.workbook().sheets[0].rows.len();
    let has_surrogate_display = legacy_surrogate_display
        || workbook.cell(SHEET, "D1").unwrap().text.as_deref()
            == Some("Visible text for isolated UTF-16 surrogates");
    let expected: Vec<_> = (2..=rows)
        .map(|row| {
            let mut cell = workbook.cell(SHEET, &format!("B{row}")).unwrap();
            // Column D records Excel's visible text when a result contains
            // an isolated surrogate, which a Rust string cannot represent.
            if has_surrogate_display {
                if let Some(display) = workbook.cell(SHEET, &format!("D{row}")).unwrap().text {
                    cell.text = Some(display);
                }
            }
            cell
        })
        .collect();
    assert!(!expected.is_empty());

    let edits: Vec<_> = expected
        .iter()
        .enumerate()
        .map(|(index, cell)| {
            (
                format!("C{}", index + 2),
                CellInput::Formula(cell.formula.clone().expect("fixture formula")),
            )
        })
        .collect();
    ironcalc_base::clock::with_milliseconds(CAPTURE_TIME_MS, || workbook.set_cells(SHEET, &edits))
        .expect("calculate formulas");
    assert_eq!(
        workbook.workbook().compatibility_version,
        compatibility_version
    );
    compare_exported_formula_results(
        &workbook,
        &expected,
        'C',
        relative_tolerance,
        absolute_tolerance,
    );
}

fn compare_exported_formula_results(
    workbook: &HeadlessWorkbook,
    expected: &[CellView],
    column: char,
    relative_tolerance: f64,
    absolute_tolerance: impl Fn(&str) -> f64,
) -> HeadlessWorkbook {
    let saved = workbook.export_bytes().expect("export calculated workbook");
    let reopened = HeadlessWorkbook::open(&saved).expect("read exported formula caches");
    assert_eq!(
        reopened.workbook().compatibility_version,
        workbook.workbook().compatibility_version
    );
    let mut mismatches = Vec::new();
    for (stage, book) in [("calculated", workbook), ("saved", &reopened)] {
        for (index, expected) in expected.iter().enumerate() {
            let address = format!("{column}{}", index + 2);
            let actual = book.cell("Cases", &address).unwrap();
            let numbers_match = match (actual.number, expected.number) {
                (Some(actual), Some(value)) => {
                    let formula = expected.formula.as_deref().unwrap();
                    (actual - value).abs()
                        <= (relative_tolerance * value.abs()).max(absolute_tolerance(formula))
                }
                (actual, expected) => actual == expected,
            };
            if !numbers_match
                || actual.kind != expected.kind
                || actual.text != expected.text
                || actual.formula.is_none()
            {
                mismatches.push(format!(
                    "{stage} {address} {}: JADE {:?}, Excel {:?}",
                    expected.formula.as_deref().unwrap(),
                    (actual.kind, actual.number, actual.text),
                    (expected.kind, expected.number, &expected.text)
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    reopened
}

#[test]
fn windows_excel_r21_timevalue_clock() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-timevalue-clock-r21.xlsx"
    ));
}

#[test]
fn windows_excel_r21_month_shift_coercion_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-month-shift-coercion-1900-r21.xlsx"
    ));
}

#[test]
fn windows_excel_r21_month_shift_coercion_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-month-shift-coercion-1904-r21.xlsx"
    ));
}

#[test]
fn windows_excel_r21_datevalue_calendar_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datevalue-calendar-1900-r21.xlsx"
    ));
}

#[test]
fn windows_excel_r21_datevalue_calendar_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-datevalue-calendar-1904-r21.xlsx"
    ));
}

#[test]
fn windows_excel_r21_timevalue_dated_clock_1900() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-timevalue-dated-clock-1900-r21.xlsx"
    ));
}

#[test]
fn windows_excel_r21_timevalue_dated_clock_1904() {
    compare_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-timevalue-dated-clock-1904-r21.xlsx"
    ));
}

#[test]
fn windows_excel_lenb_array_operands_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-lenb-array-operands-1900.xlsx"
    ));
}

#[test]
fn windows_excel_lenb_array_operands_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-lenb-array-operands-1904.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_nested_arrays_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-nested-arrays-1900.xlsx"
    ));
}

#[test]
fn windows_excel_dbcs_nested_arrays_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-dbcs-nested-arrays-1904.xlsx"
    ));
}

#[test]
fn windows_excel_text_search_nested_arrays_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-search-nested-arrays-1900.xlsx"
    ));
}

#[test]
fn windows_excel_text_search_nested_arrays_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-search-nested-arrays-1904.xlsx"
    ));
}

#[test]
fn windows_excel_text_slice_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-slice-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_text_slice_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-slice-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_text_normalization_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-normalization-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_text_normalization_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-normalization-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_text_formatting_codes_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-formatting-codes-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_text_formatting_codes_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-text-formatting-codes-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_numeric_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numeric-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_numeric_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-numeric-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_date_time_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-time-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_date_time_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-date-time-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_logical_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-logical-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_logical_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-logical-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_type_inspection_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-type-inspection-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_type_inspection_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-type-inspection-nested-ranges-1904.xlsx"
    ));
}

#[test]
fn windows_excel_n_t_reference_origin_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-n-t-reference-origin-1900.xlsx"
    ));
}

#[test]
fn windows_excel_n_t_reference_origin_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-n-t-reference-origin-1904.xlsx"
    ));
}

#[test]
fn windows_excel_formula_queries_extents_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-formula-queries-extents-1900.xlsx"
    ));
}

#[test]
fn windows_excel_formula_queries_extents_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-formula-queries-extents-1904.xlsx"
    ));
}

#[test]
fn windows_excel_type_formula_modes_1900() {
    compare_type_formula_modes(include_bytes!(
        "../../../public/fixtures/windows-excel-type-formula-modes-1900.xlsx"
    ));
}

#[test]
fn windows_excel_type_formula_modes_1904() {
    compare_type_formula_modes(include_bytes!(
        "../../../public/fixtures/windows-excel-type-formula-modes-1904.xlsx"
    ));
}

#[test]
fn windows_excel_error_type_nested_ranges_1900() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-error-type-nested-ranges-1900.xlsx"
    ));
}

#[test]
fn windows_excel_error_type_nested_ranges_1904() {
    compare_imported_and_reauthored_formulas(include_bytes!(
        "../../../public/fixtures/windows-excel-error-type-nested-ranges-1904.xlsx"
    ));
}

fn compare_type_formula_modes(bytes: &[u8]) {
    compare_imported_formulas(bytes);

    let mut workbook = HeadlessWorkbook::open(bytes).unwrap();
    let rows = 2..=workbook.workbook().sheets[0].rows.len();
    let expected: Vec<_> = rows
        .clone()
        .map(|row| workbook.cell("Cases", &format!("D{row}")).unwrap())
        .collect();
    let edits: Vec<_> = rows
        .map(|row| {
            let cell = workbook.cell("Cases", &format!("B{row}")).unwrap();
            (format!("C{row}"), CellInput::Formula(cell.formula.unwrap()))
        })
        .collect();
    workbook.set_cells("Cases", &edits).unwrap();
    compare_exported_formula_results(&workbook, &expected, 'C', 0.0, |_| 0.0);
}

#[test]
fn windows_excel_type_formula_modes_computed_1900() {
    compare_type_formula_modes(include_bytes!(
        "../../../public/fixtures/windows-excel-type-formula-modes-computed-1900.xlsx"
    ));
}

#[test]
fn windows_excel_type_formula_modes_computed_1904() {
    compare_type_formula_modes(include_bytes!(
        "../../../public/fixtures/windows-excel-type-formula-modes-computed-1904.xlsx"
    ));
}
