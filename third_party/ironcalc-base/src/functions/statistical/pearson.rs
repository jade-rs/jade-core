use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, types::CellReferenceIndex},
    model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_pearson(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fn_correl(args, cell)
    }

    pub(crate) fn fn_rsq(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.calculate_paired(args, cell, |moments| {
            let correlation = moments.correlation(cell)?;
            Ok(correlation * correlation)
        })
    }
}
