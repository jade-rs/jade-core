use super::{
    append, apply, conditional_indexes, escape, nodes, owned, valid_count, valid_namespace,
    worksheet_metadata_links, Node, OpcPackage, Result, Splice,
};
use std::collections::BTreeMap;

pub(crate) const RICH_NAMESPACE: &str =
    "http://schemas.microsoft.com/office/spreadsheetml/2017/richdata";
const RICH_EXTENSION: &str = "{3e2802c4-a4d2-4d8b-9148-e3be6c30e623}";

/// Adds CALC and generic SPILL values after the existing metadata indexes.
pub(crate) fn append_rich_errors(
    xml: &str,
    package: &OpcPackage,
    workbook: &str,
    relationships: &jade_opc::Relationships,
) -> Result<Option<(String, [u32; 2])>> {
    if conditional_indexes(xml)? {
        return Ok(None);
    }
    let tree = nodes(xml)?;
    let [root] = tree[0].children.as_slice() else {
        return Ok(None);
    };
    let root = *root;
    let namespace = &tree[root].namespace;
    if tree[root].name != "metadata" || !valid_namespace(namespace) {
        return Ok(None);
    }
    let types = owned(&tree, root, "metadataTypes");
    let values = owned(&tree, root, "valueMetadata");
    if types.len() > 1
        || values.len() > 1
        || owned(&tree, root, "futureMetadata")
            .iter()
            .any(|&i| tree[i].attr("name") == Some("XLRICHVALUE"))
    {
        return Ok(None);
    }
    let type_entries = types
        .first()
        .map(|&i| owned(&tree, i, "metadataType"))
        .unwrap_or_default();
    let blocks = values
        .first()
        .map(|&i| owned(&tree, i, "bk"))
        .unwrap_or_default();
    if type_entries
        .iter()
        .any(|&i| tree[i].attr("name") == Some("XLRICHVALUE"))
        || types
            .first()
            .is_some_and(|&i| !valid_count(&tree[i], type_entries.len()))
        || values
            .first()
            .is_some_and(|&i| !valid_count(&tree[i], blocks.len()))
    {
        return Ok(None);
    }
    for kind in ["cellMetadata", "valueMetadata"] {
        for block in owned(&tree, root, kind)
            .into_iter()
            .flat_map(|i| owned(&tree, i, "bk"))
        {
            if owned(&tree, block, "rc").iter().any(|&i| {
                tree[i]
                    .index("t")
                    .is_none_or(|index| index == 0 || index > type_entries.len())
            }) {
                return Ok(None);
            }
        }
    }
    if !valid_sheet_links(package, workbook, relationships, blocks.len())? {
        return Ok(None);
    }
    let new_count = blocks.len() + 2;
    let Ok(spill_vm) = u32::try_from(new_count) else {
        return Ok(None);
    };
    let indexes = [spill_vm - 1, spill_vm];
    let xmlns = format!(" xmlns=\"{}\"", escape(namespace));
    let metadata_type = format!("<metadataType{xmlns} name=\"XLRICHVALUE\" minSupportedVersion=\"120000\" copy=\"1\" pasteAll=\"1\" pasteValues=\"1\" merge=\"1\" splitFirst=\"1\" rowColShift=\"1\" clearFormats=\"1\" clearComments=\"1\" assign=\"1\" coerce=\"1\"/>");
    let future_blocks = [0, 1].map(|index| future_block("", index));
    let future = format!(
        "<futureMetadata{xmlns} name=\"XLRICHVALUE\" count=\"2\">{}</futureMetadata>",
        future_blocks.concat()
    );
    let rich_type = type_entries.len() + 1;
    let value = format!(
        "<bk{xmlns}><rc t=\"{rich_type}\" v=\"0\"/></bk><bk{xmlns}><rc t=\"{rich_type}\" v=\"1\"/></bk>"
    );
    if tree[root].empty {
        let mut reader = quick_xml::Reader::from_str(&xml[tree[root].start..tree[root].head_end]);
        let quick_xml::events::Event::Empty(head) = reader.read_event()? else {
            return Ok(None);
        };
        let head = crate::patch::element_head(&head)?;
        let text = format!("{head}<metadataTypes{xmlns} count=\"1\">{metadata_type}</metadataTypes>{future}<valueMetadata{xmlns} count=\"2\">{value}</valueMetadata></{}>", tree[root].qualified);
        return Ok(Some((
            apply(
                xml,
                vec![Splice {
                    start: tree[root].start,
                    end: tree[root].head_end,
                    text,
                }],
            ),
            indexes,
        )));
    }
    let mut splices = Vec::new();
    let mut inserts = BTreeMap::<usize, String>::new();
    if let Some(&index) = types.first() {
        append(
            xml,
            &tree[index],
            type_entries.len() + 1,
            &metadata_type,
            &mut splices,
        )?;
    } else {
        inserts
            .entry(tree[root].head_end)
            .or_default()
            .push_str(&format!(
                "<metadataTypes{xmlns} count=\"1\">{metadata_type}</metadataTypes>"
            ));
    }
    let before = |names: &[&str]| {
        tree[root]
            .children
            .iter()
            .map(|&index| &tree[index])
            .find(|node| node.namespace == *namespace && names.contains(&node.name.as_str()))
            .map_or(tree[root].close, |node| node.start)
    };
    inserts
        .entry(before(&["cellMetadata", "valueMetadata", "extLst"]))
        .or_default()
        .push_str(&future);
    if let Some(&index) = values.first() {
        append(xml, &tree[index], new_count, &value, &mut splices)?;
    } else {
        inserts
            .entry(before(&["extLst"]))
            .or_default()
            .push_str(&format!(
                "<valueMetadata{xmlns} count=\"2\">{value}</valueMetadata>"
            ));
    }
    splices.extend(inserts.into_iter().map(|(start, text)| Splice {
        start,
        end: start,
        text,
    }));
    Ok(Some((apply(xml, splices), indexes)))
}

pub(crate) fn append_existing_rich_errors(
    sources: [&str; 3],
    records: &[(&str, &str)],
    package: &OpcPackage,
    workbook: &str,
    relationships: &jade_opc::Relationships,
) -> Result<Option<([String; 3], u32)>> {
    let [metadata, data, structures] = sources;
    let Some((data_tree, data_root)) = rich_root(data, "rvData") else {
        return Ok(None);
    };
    let Some((structure_tree, structure_root)) = rich_root(structures, "rvStructures") else {
        return Ok(None);
    };
    let (Some(old_data), Some(old_structures)) = (
        records_in(&data_tree, data_root, "rv"),
        records_in(&structure_tree, structure_root, "s"),
    ) else {
        return Ok(None);
    };

    // Error-only structures have integer values, so no existing record can
    // have a nested rich reference that would resolve to an appended entry.
    let Some(key_counts) = old_structures
        .iter()
        .map(|&index| {
            let keys = records_in(&structure_tree, index, "k")?;
            (structure_tree[index].attr("t") == Some("_error")
                && !keys.is_empty()
                && keys.iter().all(|&key| {
                    structure_tree[key].attr("t") == Some("i")
                        && structure_tree[key].children.is_empty()
                }))
            .then_some(keys.len())
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    if old_data.iter().any(|&index| {
        let structure = data_tree[index].index("s").and_then(|i| key_counts.get(i));
        let values = records_in(&data_tree, index, "v");
        !matches!((structure, values), (Some(&count), Some(values))
            if count == values.len() && values.iter().all(|&value| data_tree[value].children.is_empty()))
    }) {
        return Ok(None);
    }

    let Some((metadata, first_vm)) = append_to_rich_metadata(
        metadata,
        old_data.len(),
        records.len(),
        package,
        workbook,
        relationships,
    )?
    else {
        return Ok(None);
    };
    let mut new_data = String::new();
    let mut new_structures = String::new();
    for (offset, (keys, values)) in records.iter().enumerate() {
        let index = old_structures.len() + offset;
        new_structures.push_str(&format!(
            "<s xmlns=\"{RICH_NAMESPACE}\" t=\"_error\">{keys}</s>"
        ));
        new_data.push_str(&format!(
            "<rv xmlns=\"{RICH_NAMESPACE}\" s=\"{index}\">{values}</rv>"
        ));
    }
    let append_records = |xml, node, count, entries: &str| -> Result<String> {
        let mut splices = Vec::new();
        append(xml, node, count, entries, &mut splices)?;
        Ok(apply(xml, splices))
    };
    let data = append_records(
        data,
        &data_tree[data_root],
        old_data.len() + records.len(),
        &new_data,
    )?;
    let structures = append_records(
        structures,
        &structure_tree[structure_root],
        old_structures.len() + records.len(),
        &new_structures,
    )?;
    Ok(Some(([metadata, data, structures], first_vm)))
}

fn rich_root(xml: &str, name: &str) -> Option<(Vec<Node>, usize)> {
    let tree = nodes(xml).ok()?;
    let &[root] = tree[0].children.as_slice() else {
        return None;
    };
    (tree[root].namespace == RICH_NAMESPACE && tree[root].name == name).then_some((tree, root))
}

fn records_in<'a>(tree: &'a [Node], parent: usize, name: &str) -> Option<&'a [usize]> {
    let children = &tree[parent].children;
    (valid_count(&tree[parent], children.len())
        && children
            .iter()
            .all(|&i| tree[i].namespace == tree[parent].namespace && tree[i].name == name))
    .then_some(children.as_slice())
}

fn future_block(xmlns: &str, index: usize) -> String {
    format!("<bk{xmlns}><extLst><ext uri=\"{RICH_EXTENSION}\"><rvb xmlns=\"{RICH_NAMESPACE}\" i=\"{index}\"/></ext></extLst></bk>")
}

fn append_to_rich_metadata(
    xml: &str,
    first_data: usize,
    new_records: usize,
    package: &OpcPackage,
    workbook: &str,
    relationships: &jade_opc::Relationships,
) -> Result<Option<(String, u32)>> {
    if conditional_indexes(xml)? {
        return Ok(None);
    }
    let tree = nodes(xml)?;
    let &[root] = tree[0].children.as_slice() else {
        return Ok(None);
    };
    let namespace = &tree[root].namespace;
    if tree[root].name != "metadata" || !valid_namespace(namespace) {
        return Ok(None);
    }
    let types = owned(&tree, root, "metadataTypes");
    let values = owned(&tree, root, "valueMetadata");
    let (&[types], &[values]) = (types.as_slice(), values.as_slice()) else {
        return Ok(None);
    };
    let (Some(types), Some(values_blocks)) = (
        records_in(&tree, types, "metadataType"),
        records_in(&tree, values, "bk"),
    ) else {
        return Ok(None);
    };
    let rich_types = types
        .iter()
        .enumerate()
        .filter_map(|(index, &i)| {
            (tree[i].attr("name") == Some("XLRICHVALUE")).then_some(index + 1)
        })
        .collect::<Vec<_>>();
    let rich_futures = owned(&tree, root, "futureMetadata")
        .into_iter()
        .filter(|&i| tree[i].attr("name") == Some("XLRICHVALUE"))
        .collect::<Vec<_>>();
    let (&[rich_type], &[future]) = (rich_types.as_slice(), rich_futures.as_slice()) else {
        return Ok(None);
    };
    let Some(future_blocks) = records_in(&tree, future, "bk") else {
        return Ok(None);
    };
    for &block in future_blocks {
        let Some(&[list]) = records_in(&tree, block, "extLst") else {
            return Ok(None);
        };
        let Some(&[extension]) = records_in(&tree, list, "ext") else {
            return Ok(None);
        };
        let &[record] = tree[extension].children.as_slice() else {
            return Ok(None);
        };
        if !tree[extension]
            .attr("uri")
            .is_some_and(|uri| uri.eq_ignore_ascii_case(RICH_EXTENSION))
            || tree[record].name != "rvb"
            || tree[record].namespace != RICH_NAMESPACE
            || tree[record].index("i").is_none_or(|i| i >= first_data)
        {
            return Ok(None);
        }
    }
    for kind in ["cellMetadata", "valueMetadata"] {
        for container in owned(&tree, root, kind) {
            let Some(blocks) = records_in(&tree, container, "bk") else {
                return Ok(None);
            };
            for &block in blocks {
                let Some(links) = records_in(&tree, block, "rc") else {
                    return Ok(None);
                };
                if links.iter().any(|&link| {
                    tree[link].index("t").is_none_or(|kind| {
                        kind == 0
                            || kind > types.len()
                            || kind == rich_type
                                && tree[link]
                                    .index("v")
                                    .is_none_or(|v| v >= future_blocks.len())
                    })
                }) {
                    return Ok(None);
                }
            }
        }
    }
    if !valid_sheet_links(package, workbook, relationships, values_blocks.len())?
        || u32::try_from(values_blocks.len() + new_records).is_err()
    {
        return Ok(None);
    }

    let xmlns = format!(" xmlns=\"{}\"", escape(namespace));
    let mut future_xml = String::new();
    let mut values_xml = String::new();
    for offset in 0..new_records {
        future_xml.push_str(&future_block(&xmlns, first_data + offset));
        let v = future_blocks.len() + offset;
        values_xml.push_str(&format!(
            "<bk{xmlns}><rc t=\"{rich_type}\" v=\"{v}\"/></bk>"
        ));
    }
    let mut splices = Vec::new();
    append(
        xml,
        &tree[future],
        future_blocks.len() + new_records,
        &future_xml,
        &mut splices,
    )?;
    append(
        xml,
        &tree[values],
        values_blocks.len() + new_records,
        &values_xml,
        &mut splices,
    )?;
    Ok(Some((apply(xml, splices), values_blocks.len() as u32 + 1)))
}

fn valid_sheet_links(
    package: &OpcPackage,
    workbook: &str,
    relationships: &jade_opc::Relationships,
    old_count: usize,
) -> Result<bool> {
    for rel in relationships
        .by_type_suffix("/worksheet")
        .into_iter()
        .filter(|rel| !rel.external)
    {
        let part = jade_opc::resolve_target(workbook, &rel.target);
        let Some(sheet) = package.part_str(&part)? else {
            return Ok(false);
        };
        let Some(links) = worksheet_metadata_links(&sheet, "vm")? else {
            return Ok(false);
        };
        if links
            .iter()
            .any(|index| index.is_none_or(|i| i == 0 || i > old_count))
        {
            return Ok(false);
        }
    }
    Ok(true)
}
