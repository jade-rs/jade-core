use std::collections::{BTreeMap, HashSet};

use jade_opc::{parse_relationships, rels_part_name, resolve_target, OpcPackage};
use jade_xlsx_reader::{rich_value_error::calc_value_metadata, CellRef, CellValue};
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
const DATA: &str = r#"<rvData xmlns="http://schemas.microsoft.com/office/spreadsheetml/2017/richdata" count="1"><rv s="0"><v>13</v><v>3</v></rv></rvData>"#;
const STRUCTURE: &str = r#"<rvStructures xmlns="http://schemas.microsoft.com/office/spreadsheetml/2017/richdata" count="1"><s t="_error"><k n="errorType" t="i"/><k n="subType" t="i"/></s></rvStructures>"#;

pub(crate) fn existing_indexes(package: &OpcPackage) -> Result<Vec<u32>> {
    Ok(calc_value_metadata(package, &workbook_part_name(package)?)?)
}

/// XLSX uses a legacy #VALUE! cache plus a rich-error vm index for #CALC!.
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
                if error == "#CALC!"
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
            if matches!(&cell.value, CachedValue::Error(error) if error == "#CALC!") {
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
    let mut index = None;
    for (part, references) in references {
        let xml = package
            .part_str(part)?
            .ok_or_else(|| WriteError::MissingPart(part.into()))?;
        let encoded = encode_sheet(&xml, &references, || {
            if let Some(index) = index {
                return Ok(index);
            }
            let workbook = workbook_part_name(package)?;
            let resolved = match calc_value_metadata(package, &workbook)?.first() {
                Some(&index) => Some(index),
                None => install_calc_error(package, &workbook)?,
            };
            index = Some(resolved);
            Ok(resolved)
        })?;
        if encoded != xml {
            package.replace(part, encoded.into_bytes());
        }
    }
    Ok(())
}

fn install_calc_error(package: &mut OpcPackage, workbook: &str) -> Result<Option<u32>> {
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
    let Some((metadata, index)) =
        crate::array_metadata::append_calc_error(&source, package, workbook, &relationships)?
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
        ("richData/jadeCalcValues", DATA, DATA_TYPE, DATA_REL),
        (
            "richData/jadeCalcStructure",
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
    Ok(Some(index))
}

fn encode_sheet(
    xml: &str,
    references: &HashSet<CellRef>,
    metadata_index: impl FnOnce() -> Result<Option<u32>>,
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
        let mut needs_metadata = false;
        for span in cell.values {
            let mut reader = Reader::from_str(&xml[span.clone()]);
            let Event::Start(value) = reader.read_event()? else {
                continue;
            };
            if !matches!(reader.read_event()?, Event::Text(text) if &text[..] == b"#CALC!") {
                continue;
            }
            let head = element_head(&value)?;
            let name = qualified_name(value.name().as_ref());
            splices.push(Splice {
                start: span.start,
                end: span.end,
                text: format!("{head}#VALUE!</{name}>"),
            });
            needs_metadata = true;
        }
        if needs_metadata {
            heads.push((cell.range.start, cell.head_end, element));
        }
    }
    if !heads.is_empty() {
        if let Some(index) = metadata_index()? {
            for (start, end, element) in heads {
                let head = element_head_with_attribute(&element, b"vm", &index.to_string(), false)?;
                splices.push(Splice {
                    start,
                    end,
                    text: head,
                });
            }
        }
    }
    Ok(apply(xml, splices))
}
