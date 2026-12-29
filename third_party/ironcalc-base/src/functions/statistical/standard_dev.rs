use super::variance::DispersionKind;
use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, types::CellReferenceIndex},
    model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_stdev_p(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::Population, f64::sqrt)
    }

    pub(crate) fn fn_stdev_s(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::Sample, f64::sqrt)
    }

    pub(crate) fn fn_stdeva(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::SampleA, f64::sqrt)
    }

    pub(crate) fn fn_stdevpa(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::PopulationA, f64::sqrt)
    }
}
