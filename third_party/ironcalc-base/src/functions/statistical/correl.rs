use crate::expressions::types::CellReferenceIndex;
use crate::{calc_result::CalcResult, expressions::parser::Node, model::Model};

impl<'a> Model<'a> {
    pub(crate) fn fn_correl(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.calculate_paired(args, cell, |moments| moments.correlation(cell))
    }

    pub(crate) fn fn_slope(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.calculate_paired(args, cell, |moments| moments.slope(cell))
    }

    pub(crate) fn fn_intercept(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.calculate_paired(args, cell, |moments| moments.intercept(cell))
    }

    pub(crate) fn fn_steyx(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.calculate_paired(args, cell, |moments| moments.standard_error(cell))
    }
}
