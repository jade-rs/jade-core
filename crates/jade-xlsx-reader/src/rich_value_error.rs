//! Resolves Excel's rich error values without editing any package part.
use std::collections::BTreeMap;

use jade_opc::{OpcPackage, Relationships};
use quick_xml::{events::Event, name::ResolveResult, NsReader};

const SHEET_METADATA: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/sheetMetadata";
const STRICT_SHEET_METADATA: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/sheetMetadata";
const DATA_REL: &str = "http://schemas.microsoft.com/office/2017/06/relationships/rdRichValue";
const STRUCTURE_REL: &str =
    "http://schemas.microsoft.com/office/2017/06/relationships/rdRichValueStructure";
const RICH: &str = "http://schemas.microsoft.com/office/spreadsheetml/2017/richdata";
const RICH_EXTENSION: &str = "{3E2802C4-A4D2-4D8B-9148-E3BE6C30E623}";
const RICH_TYPE: &str = "XLRICHVALUE";

/// The one-based value metadata indexes that encode the modern `#CALC!` error.
/// An unsupported or ambiguous rich value part yields an empty list.
pub fn calc_value_metadata(package: &OpcPackage, workbook: &str) -> crate::Result<Vec<u32>> {
    Ok(value_error_metadata(package, workbook)?
        .into_iter()
        .filter_map(|(index, error)| (error == "#CALC!").then_some(index))
        .collect())
}

/// The stored spreadsheet errors indexed by their one-based value metadata.
pub fn value_error_metadata(
    package: &OpcPackage,
    workbook: &str,
) -> crate::Result<BTreeMap<u32, &'static str>> {
    Ok(workbook_error_metadata(package, workbook)?
        .into_iter()
        .filter_map(|(index, error)| Some((u32::try_from(index).ok()?, error.token)))
        .collect())
}

/// A spill error that describes a sheet boundary without a blocking-cell offset.
pub fn reusable_spill_value_metadata(
    package: &OpcPackage,
    workbook: &str,
) -> crate::Result<Option<u32>> {
    Ok(workbook_error_metadata(package, workbook)?
        .into_iter()
        .find_map(|(index, error)| {
            error
                .reusable_spill
                .then(|| u32::try_from(index).ok())
                .flatten()
        }))
}

fn workbook_error_metadata(
    package: &OpcPackage,
    workbook: &str,
) -> crate::Result<BTreeMap<usize, RichError>> {
    let workbook_links = match package.part_text(&jade_opc::rels_part_name(workbook))? {
        Some(xml) => jade_opc::parse_relationships(xml)?,
        None => Relationships::default(),
    };
    Ok(read_rich_error_metadata(package, workbook, &workbook_links).unwrap_or_default())
}

struct RichError {
    token: &'static str,
    reusable_spill: bool,
}

pub(crate) fn rich_error_metadata(
    package: &OpcPackage,
    workbook: &str,
    workbook_links: &Relationships,
) -> BTreeMap<usize, &'static str> {
    read_rich_error_metadata(package, workbook, workbook_links)
        .unwrap_or_default()
        .into_iter()
        .map(|(index, error)| (index, error.token))
        .collect()
}

fn read_rich_error_metadata(
    package: &OpcPackage,
    workbook: &str,
    workbook_links: &Relationships,
) -> Option<BTreeMap<usize, RichError>> {
    let metadata = related_part(
        &[(workbook, workbook_links)],
        &[SHEET_METADATA, STRICT_SHEET_METADATA],
    )?;
    let metadata_links = read_relationships(package, &metadata)?;
    // MS-XLSX specifies links from metadata to data, then to structures.
    // Excel for Windows also writes both rich part links on the workbook.
    let data = related_part(
        &[(&metadata, &metadata_links), (workbook, workbook_links)],
        &[DATA_REL],
    )?;
    let data_links = read_relationships(package, &data)?;
    let structures = related_part(
        &[(&data, &data_links), (workbook, workbook_links)],
        &[STRUCTURE_REL],
    )?;
    let structure_xml = package.part_text(&structures).ok()??;
    let error_keys = rich_error_keys(&Xml::parse(structure_xml)?)?;
    if error_keys.iter().all(Option::is_none) {
        return None;
    }
    let metadata_xml = package.part_text(&metadata).ok()??;
    let value_indexes = rich_value_indexes(&Xml::parse(metadata_xml)?)?;
    let data_xml = package.part_text(&data).ok()??;
    let rich_values = Xml::parse(data_xml)?;
    let root = rich_values.root("rvData", &[RICH])?;
    let values = rich_values.ordered_children(root, "rv", true)?;

    Some(
        value_indexes
            .into_iter()
            .enumerate()
            .filter_map(|(vm, rich_index)| {
                let rich_value = values.get(rich_index?)?;
                let keys = error_keys.get(rich_value.index("s")?)?.as_ref()?;
                let record = rich_values.ordered_children(rich_value, "v", true)?;
                if record.len() != keys.count {
                    return None;
                }
                let read = |index: usize| {
                    let value = record.get(index)?;
                    if !value.children.is_empty() {
                        return None;
                    }
                    value.text.trim().parse::<u32>().ok()
                };
                let token = match read(keys.error_type)? {
                    8 => "#SPILL!",
                    13 => "#CALC!",
                    _ => return None,
                };
                let reusable_spill = token == "#SPILL!"
                    && keys.count == 4
                    && keys.spill_fields.is_some_and(|[column, row, subtype]| {
                        read(column) == Some(0) && read(row) == Some(0) && read(subtype) == Some(3)
                    });
                Some((
                    vm + 1,
                    RichError {
                        token,
                        reusable_spill,
                    },
                ))
            })
            .collect(),
    )
}

fn read_relationships(package: &OpcPackage, owner: &str) -> Option<Relationships> {
    match package.part_text(&jade_opc::rels_part_name(owner)).ok()? {
        Some(xml) => jade_opc::parse_relationships(xml).ok(),
        None => Some(Relationships::default()),
    }
}

fn related_part(owners: &[(&str, &Relationships)], types: &[&str]) -> Option<String> {
    let mut part = None;
    for (owner, relationships) in owners {
        for link in relationships
            .all()
            .into_iter()
            .filter(|link| types.contains(&link.relationship_type.as_str()))
        {
            if link.external {
                return None;
            }
            let target = jade_opc::resolve_target(owner, &link.target);
            if part.as_ref().is_some_and(|old| old != &target) {
                return None;
            }
            part = Some(target);
        }
    }
    part
}

struct RichErrorKeys {
    count: usize,
    error_type: usize,
    spill_fields: Option<[usize; 3]>,
}

fn rich_error_keys(xml: &Xml) -> Option<Vec<Option<RichErrorKeys>>> {
    let root = xml.root("rvStructures", &[RICH])?;
    Some(
        xml.ordered_children(root, "s", true)?
            .into_iter()
            .map(|structure| {
                if structure.attribute("t") != Some("_error") {
                    return None;
                }
                let keys = xml.ordered_children(structure, "k", true)?;
                let integer_key = |name: &str| {
                    let (index, key) = unique(
                        keys.iter()
                            .enumerate()
                            .filter(|(_, key)| key.attribute("n") == Some(name)),
                    )?;
                    (key.attribute("t") == Some("i")).then_some(index)
                };
                let spill_fields = || {
                    Some([
                        integer_key("colOffset")?,
                        integer_key("rwOffset")?,
                        integer_key("subType")?,
                    ])
                };
                Some(RichErrorKeys {
                    count: keys.len(),
                    error_type: integer_key("errorType")?,
                    spill_fields: spill_fields(),
                })
            })
            .collect(),
    )
}

fn rich_value_indexes(xml: &Xml) -> Option<Vec<Option<usize>>> {
    let root = xml.root(
        "metadata",
        &[
            "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
            "http://purl.oclc.org/ooxml/spreadsheetml/main",
        ],
    )?;
    let types = unique(xml.children(root, &root.namespace, "metadataTypes"))?;
    let (kind, _) = unique(
        xml.ordered_children(types, "metadataType", false)?
            .into_iter()
            .enumerate()
            .filter(|(_, record)| record.attribute("name") == Some(RICH_TYPE)),
    )?;
    let future = unique(
        xml.children(root, &root.namespace, "futureMetadata")
            .filter(|record| record.attribute("name") == Some(RICH_TYPE)),
    )?;
    let records: Vec<_> = xml
        .ordered_children(future, "bk", false)?
        .into_iter()
        .map(|block| {
            let list = unique(xml.children(block, &root.namespace, "extLst"))?;
            let extension = unique(xml.children(list, &root.namespace, "ext").filter(|node| {
                node.attribute("uri")
                    .is_some_and(|uri| uri.eq_ignore_ascii_case(RICH_EXTENSION))
            }))?;
            unique(xml.children(extension, RICH, "rvb"))?.index("i")
        })
        .collect();
    let values = unique(xml.children(root, &root.namespace, "valueMetadata"))?;
    Some(
        xml.ordered_children(values, "bk", false)?
            .into_iter()
            .map(|block| {
                let record = unique(xml.children(block, &root.namespace, "rc"))?;
                if record.index("t") != Some(kind + 1) {
                    return None;
                }
                *records.get(record.index("v")?)?
            })
            .collect(),
    )
}

fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

#[derive(Default)]
struct Node {
    namespace: String,
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<usize>,
    text: String,
}

impl Node {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.attribute(name)?.trim().parse().ok()
    }
}

struct Xml(Vec<Node>);

impl Xml {
    fn parse(xml: &str) -> Option<Self> {
        let mut reader = NsReader::from_str(xml);
        let mut nodes = vec![Node::default()];
        let mut stack = vec![0];
        loop {
            let event = reader.read_event().ok()?;
            let opened = matches!(&event, Event::Start(_));
            match event {
                Event::Start(element) | Event::Empty(element) => {
                    let namespace = match reader.resolver().resolve_element(element.name()).0 {
                        ResolveResult::Bound(namespace) => {
                            std::str::from_utf8(namespace.as_ref()).ok()?.to_owned()
                        }
                        ResolveResult::Unbound => String::new(),
                        ResolveResult::Unknown(_) => return None,
                    };
                    let mut attributes = Vec::new();
                    for attribute in element.attributes() {
                        let attribute = attribute.ok()?;
                        let key = attribute.key.as_ref();
                        if key != b"xmlns" && !key.contains(&b':') {
                            attributes.push((
                                std::str::from_utf8(key).ok()?.to_owned(),
                                attribute
                                    .decode_and_unescape_value(reader.decoder())
                                    .ok()?
                                    .into_owned(),
                            ));
                        }
                    }
                    let index = nodes.len();
                    nodes[*stack.last()?].children.push(index);
                    nodes.push(Node {
                        namespace,
                        name: std::str::from_utf8(element.local_name().as_ref())
                            .ok()?
                            .to_owned(),
                        attributes,
                        ..Node::default()
                    });
                    if opened {
                        stack.push(index);
                    }
                }
                Event::End(_) => {
                    stack.pop()?;
                }
                Event::Text(text) => {
                    let node = &mut nodes[*stack.last()?];
                    if node.namespace == RICH && node.name == "v" {
                        node.text.push_str(&text.xml10_content().ok()?);
                    }
                }
                Event::CData(text) => {
                    let node = &mut nodes[*stack.last()?];
                    if node.namespace == RICH && node.name == "v" {
                        node.text.push_str(&text.xml10_content().ok()?);
                    }
                }
                Event::GeneralRef(_) => {
                    let node = &mut nodes[*stack.last()?];
                    if node.namespace == RICH && node.name == "v" {
                        // A reference in an otherwise numeric value must not
                        // disappear and make the remaining digits a known code.
                        node.text.push('!');
                    }
                }
                Event::DocType(_) => return None,
                Event::Eof => break,
                _ => {}
            }
        }
        (stack == [0]).then_some(Self(nodes))
    }

    fn root(&self, name: &str, namespaces: &[&str]) -> Option<&Node> {
        let node = &self.0[unique(self.0.first()?.children.iter().copied())?];
        (node.name == name && namespaces.contains(&node.namespace.as_str())).then_some(node)
    }

    fn children<'a>(
        &'a self,
        parent: &'a Node,
        namespace: &'a str,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Node> + 'a {
        parent
            .children
            .iter()
            .map(|&index| &self.0[index])
            .filter(move |node| node.namespace == namespace && node.name == name)
    }

    // Positions are defined by the records in the indexed list. Reject unfamiliar
    // containers rather than shifting the positions past an unknown MC branch.
    fn ordered_children<'a>(
        &'a self,
        parent: &'a Node,
        name: &str,
        permit_extension: bool,
    ) -> Option<Vec<&'a Node>> {
        let mut elements = Vec::new();
        for &index in &parent.children {
            let node = &self.0[index];
            if node.namespace != parent.namespace {
                return None;
            }
            if node.name == name {
                elements.push(node);
            } else if !permit_extension || !matches!(node.name.as_str(), "extLst" | "fb") {
                return None;
            }
        }
        if let Some(count) = parent.attribute("count") {
            if count.trim().parse::<usize>().ok()? != elements.len() {
                return None;
            }
        }
        Some(elements)
    }
}

#[cfg(test)]
mod tests {
    use super::{calc_value_metadata, OpcPackage};
    use crate::{read_package, CellRef, CellValue};

    const FIXTURE: &[u8] = include_bytes!("../../../public/fixtures/windows-excel-textsplit.xlsx");

    fn error_value(package: &OpcPackage) -> CellValue {
        let workbook = read_package(package).unwrap();
        workbook.sheets[0]
            .cell_at(CellRef::parse("B79").unwrap())
            .unwrap()
            .value
            .clone()
    }

    #[test]
    fn resolves_the_native_calc_error() {
        let package = OpcPackage::open(FIXTURE).unwrap();
        assert_eq!(
            calc_value_metadata(&package, "xl/workbook.xml").unwrap(),
            [1]
        );
        assert_eq!(error_value(&package), CellValue::Error("#CALC!".into()));
    }

    #[test]
    fn a_foreign_relationship_preserves_the_cached_fallback() {
        let mut package = OpcPackage::open(FIXTURE).unwrap();
        let part = "xl/_rels/workbook.xml.rels";
        let xml = package
            .required_part_text(part)
            .unwrap()
            .replace(super::DATA_REL, "urn:foreign/rdRichValue");
        package.replace(part, xml.into_bytes());
        assert!(calc_value_metadata(&package, "xl/workbook.xml")
            .unwrap()
            .is_empty());
        assert_eq!(error_value(&package), CellValue::Error("#VALUE!".into()));
    }
}
