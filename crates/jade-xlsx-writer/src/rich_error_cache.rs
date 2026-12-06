use std::collections::{BTreeMap, HashSet};

use jade_opc::{parse_relationships, rels_part_name, resolve_target, OpcPackage};
use jade_xlsx_reader::{
    rich_value_error::{calc_value_metadata, reusable_spill_value_metadata},
    CellRef, CellValue,
};
use quick_xml::{events::Event, Reader};

use crate::{
    notes::{add_relationship, ensure_override, free_part_name, relative_target},
    patch::{
        apply, cell_attribute, element_head, element_head_with_attribute, qualified_name, Splice,
    },
    workbook_part_name, CachedValue, NewValue, Result, SheetCachedValues, SheetEdits, WriteError,
};

const META_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/sheetMetadata";
const DATA_REL: &str = "http://schemas.microsoft.com/office/2017/06/relationships/rdRichValue";
const STRUCTURE_REL: &str =
    "http://schemas.microsoft.com/office/2017/06/relationships/rdRichValueStructure";
const META_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml";
const DATA_TYPE: &str = "application/vnd.ms-excel.rdRichValue+xml";
const STRUCTURE_TYPE: &str = "application/vnd.ms-excel.rdRichValueStructure+xml";
const EMPTY_METADATA: &str =
    r#"<metadata xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#;
const DATA: &str = concat!(
    r#"<rvData xmlns="http://schemas.microsoft.com/office/spreadsheetml/2017/richdata" count="2">"#,
    r#"<rv s="0"><v>13</v><v>3</v></rv><rv s="1"><v>0</v><v>8</v><v>0</v><v>3</v></rv>"#,
    "</rvData>",
);
const STRUCTURE: &str = concat!(
    r#"<rvStructures xmlns="http://schemas.microsoft.com/office/spreadsheetml/2017/richdata" count="2">"#,
    r#"<s t="_error"><k n="errorType" t="i"/><k n="subType" t="i"/></s>"#,
    r#"<s t="_error"><k n="colOffset" t="i"/><k n="errorType" t="i"/><k n="rwOffset" t="i"/><k n="subType" t="i"/></s>"#,
    "</rvStructures>",
);

#[derive(Clone, Copy)]
enum RichError {
    Calc,
    Spill,
}

impl RichError {
    fn from_token(token: &[u8]) -> Option<Self> {
        match token {
            b"#CALC!" => Some(Self::Calc),
            b"#SPILL!" => Some(Self::Spill),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ErrorIndexes {
    calc: Option<u32>,
    spill: Option<u32>,
}

impl ErrorIndexes {
    fn get(self, error: RichError) -> Option<u32> {
        match error {
            RichError::Calc => self.calc,
            RichError::Spill => self.spill,
        }
    }
}

pub(crate) fn existing_errors(package: &OpcPackage) -> Result<BTreeMap<u32, &'static str>> {
    Ok(jade_xlsx_reader::rich_value_error::value_error_metadata(
        package,
        &workbook_part_name(package)?,
    )?)
}

/// XLSX uses a legacy #VALUE! cache plus a rich-error vm index for modern errors.
pub(crate) fn encode(
    package: &mut OpcPackage,
    edits: &[SheetEdits],
    caches: &[SheetCachedValues],
) -> Result<()> {
    let mut references = BTreeMap::<&str, HashSet<CellRef>>::new();
    for sheet in edits {
        for edit in &sheet.cells {
            if matches!(
                &edit.value,
                NewValue::Error(error) | NewValue::FormulaCached { cached: CellValue::Error(error), .. }
                if RichError::from_token(error.as_bytes()).is_some()
            ) {
                references
                    .entry(&sheet.part_name)
                    .or_default()
                    .insert(edit.reference);
            }
        }
    }
    for sheet in caches {
        for cell in &sheet.cells {
            if matches!(&cell.value, CachedValue::Error(error)
                if RichError::from_token(error.as_bytes()).is_some())
            {
                references
                    .entry(&sheet.part_name)
                    .or_default()
                    .insert(cell.reference);
            }
        }
    }
    if references.is_empty() {
        return Ok(());
    }
    let mut indexes = None;
    for (part, references) in references {
        let xml = package
            .part_str(part)?
            .ok_or_else(|| WriteError::MissingPart(part.into()))?;
        let encoded = encode_sheet(&xml, &references, || {
            if let Some(indexes) = indexes {
                return Ok(indexes);
            }
            let workbook = workbook_part_name(package)?;
            let existing = ErrorIndexes {
                calc: calc_value_metadata(package, &workbook)?.first().copied(),
                spill: reusable_spill_value_metadata(package, &workbook)?,
            };
            let resolved = if existing.calc.is_none() && existing.spill.is_none() {
                install_rich_errors(package, &workbook)?.unwrap_or_default()
            } else {
                existing
            };
            indexes = Some(resolved);
            Ok(resolved)
        })?;
        if encoded != xml {
            package.replace(part, encoded.into_bytes());
        }
    }
    Ok(())
}

fn install_rich_errors(package: &mut OpcPackage, workbook: &str) -> Result<Option<ErrorIndexes>> {
    let rels_part = rels_part_name(workbook);
    let original = package.part_str(&rels_part)?;
    let relationships = original
        .as_deref()
        .map(parse_relationships)
        .transpose()?
        .unwrap_or_default();
    if !relationships.by_type_suffix("/rdRichValue").is_empty()
        || !relationships
            .by_type_suffix("/rdRichValueStructure")
            .is_empty()
        || !relationships.by_type_suffix("/rdRichValueTypes").is_empty()
    {
        // A linked data workbook can hold other rich types. Keep their indexes
        // and use the legacy error until we can safely append to their indexes.
        return Ok(None);
    }
    let existing = relationships.by_type_suffix("/sheetMetadata");
    let (meta, source, new) = match existing.as_slice() {
        [] => {
            let prefix = resolve_target(workbook, "metadata");
            (
                free_part_name(package, &prefix, ".xml"),
                EMPTY_METADATA.to_owned(),
                true,
            )
        }
        [rel] if !rel.external => {
            let meta = resolve_target(workbook, &rel.target);
            if let Some(links) = package.part_str(&rels_part_name(&meta))? {
                let links = parse_relationships(&links)?;
                if !links.by_type_suffix("/rdRichValue").is_empty() {
                    return Ok(None);
                }
            }
            let Some(source) = package.part_str(&meta)? else {
                return Ok(None);
            };
            (meta, source, false)
        }
        _ => return Ok(None),
    };
    let Some((metadata, [calc, spill])) =
        crate::array_metadata::append_rich_errors(&source, package, workbook, &relationships)?
    else {
        return Ok(None);
    };
    let mut rels = original;
    if new {
        let (updated, _) =
            add_relationship(rels.as_deref(), META_REL, &relative_target(workbook, &meta))?;
        rels = Some(updated);
        ensure_override(package, &meta, META_TYPE)?;
    }
    for (name, content, content_type, relationship) in [
        ("richData/jadeErrorValues", DATA, DATA_TYPE, DATA_REL),
        (
            "richData/jadeErrorStructure",
            STRUCTURE,
            STRUCTURE_TYPE,
            STRUCTURE_REL,
        ),
    ] {
        let part = free_part_name(package, &resolve_target(workbook, name), ".xml");
        let (updated, _) = add_relationship(
            rels.as_deref(),
            relationship,
            &relative_target(workbook, &part),
        )?;
        rels = Some(updated);
        ensure_override(package, &part, content_type)?;
        package.replace(&part, content.as_bytes().to_vec());
    }
    package.replace(&meta, metadata.into_bytes());
    if let Some(rels) = rels {
        package.replace(&rels_part, rels.into_bytes());
    }
    Ok(Some(ErrorIndexes {
        calc: Some(calc),
        spill: Some(spill),
    }))
}

fn encode_sheet(
    xml: &str,
    references: &HashSet<CellRef>,
    metadata_indexes: impl FnOnce() -> Result<ErrorIndexes>,
) -> Result<String> {
    let mut splices = Vec::new();
    let mut heads = Vec::new();
    for cell in jade_xlsx_reader::cell_content::compatible_cells(xml, references)? {
        if !cell.selected {
            continue;
        }
        let mut reader = Reader::from_str(&xml[cell.range.start..cell.head_end]);
        let Event::Start(element) = reader.read_event()? else {
            continue;
        };
        if cell_attribute(&element, b"t")?.as_deref() != Some("e") {
            continue;
        }
        let mut rich_error = None;
        for span in cell.values {
            let mut reader = Reader::from_str(&xml[span.clone()]);
            let Event::Start(value) = reader.read_event()? else {
                continue;
            };
            let Event::Text(text) = reader.read_event()? else {
                continue;
            };
            let Some(error) = RichError::from_token(&text[..]) else {
                continue;
            };
            let head = element_head(&value)?;
            let name = qualified_name(value.name().as_ref());
            splices.push(Splice {
                start: span.start,
                end: span.end,
                text: format!("{head}#VALUE!</{name}>"),
            });
            rich_error = Some(error);
        }
        if let Some(error) = rich_error {
            heads.push((cell.range.start, cell.head_end, element, error));
        }
    }
    if !heads.is_empty() {
        let indexes = metadata_indexes()?;
        for (start, end, element, error) in heads {
            let Some(index) = indexes.get(error) else {
                continue;
            };
            let head = element_head_with_attribute(&element, b"vm", &index.to_string(), false)?;
            splices.push(Splice {
                start,
                end,
                text: head,
            });
        }
    }
    Ok(apply(xml, splices))
}
