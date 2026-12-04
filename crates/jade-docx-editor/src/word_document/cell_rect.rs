//! A range from outside a table into it selects whole rows, as in Word; see
//! [`WordDocument::table_row_paragraphs`].

use super::*;

impl WordDocument {
    /// Each row's paragraphs (nested tables' included) of table `order`.
    pub(crate) fn table_row_paragraphs(&self, order: usize) -> Vec<Vec<usize>> {
        let Some(table) = self.table_by_order(order) else {
            return Vec::new();
        };
        let index_of: HashMap<XmlNodeId, usize> = (0..self.paragraph_count())
            .filter_map(|index| self.paragraph(index)?.node_id.map(|id| (id, index)))
            .collect();
        table
            .rows
            .iter()
            .map(|row| {
                let mut paragraphs = Vec::new();
                for cell in &row.cells {
                    collect_paragraphs(&cell.blocks, &index_of, &mut paragraphs);
                }
                paragraphs
            })
            .collect()
    }
}

fn collect_paragraphs(
    elements: &[BodyElement],
    index_of: &HashMap<XmlNodeId, usize>,
    paragraphs: &mut Vec<usize>,
) {
    for element in elements {
        match element {
            BodyElement::Paragraph(paragraph) => {
                if let Some(index) = paragraph.node_id.and_then(|id| index_of.get(&id)) {
                    paragraphs.push(*index);
                }
            }
            BodyElement::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        collect_paragraphs(&cell.blocks, index_of, paragraphs);
                    }
                }
            }
            BodyElement::Math(_) => {}
        }
    }
}
