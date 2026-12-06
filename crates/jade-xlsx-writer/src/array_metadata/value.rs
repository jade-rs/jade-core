use super::{
    append, apply, conditional_indexes, escape, nodes, owned, valid_count, valid_namespace,
    worksheet_metadata_links, OpcPackage, Result, Splice,
};
use std::collections::BTreeMap;

/// Adds an error value without changing the meaning of existing metadata indexes.
pub(crate) fn append_calc_error(
    xml: &str,
    package: &OpcPackage,
    workbook: &str,
    relationships: &jade_opc::Relationships,
) -> Result<Option<(String, u32)>> {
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
    for rel in relationships
        .by_type_suffix("/worksheet")
        .into_iter()
        .filter(|rel| !rel.external)
    {
        let part = jade_opc::resolve_target(workbook, &rel.target);
        let Some(sheet) = package.part_str(&part)? else {
            return Ok(None);
        };
        let Some(links) = worksheet_metadata_links(&sheet, "vm")? else {
            return Ok(None);
        };
        if links
            .iter()
            .any(|index| index.is_none_or(|i| i == 0 || i > blocks.len()))
        {
            return Ok(None);
        }
    }
    let Some(vm) = u32::try_from(blocks.len() + 1).ok() else {
        return Ok(None);
    };
    let xmlns = format!(" xmlns=\"{}\"", escape(namespace));
    let metadata_type = format!("<metadataType{xmlns} name=\"XLRICHVALUE\" minSupportedVersion=\"120000\" copy=\"1\" pasteAll=\"1\" pasteValues=\"1\" merge=\"1\" splitFirst=\"1\" rowColShift=\"1\" clearFormats=\"1\" clearComments=\"1\" assign=\"1\" coerce=\"1\"/>");
    let future = format!("<futureMetadata{xmlns} name=\"XLRICHVALUE\" count=\"1\"><bk><extLst><ext uri=\"{{3e2802c4-a4d2-4d8b-9148-e3be6c30e623}}\"><rvb xmlns=\"http://schemas.microsoft.com/office/spreadsheetml/2017/richdata\" i=\"0\"/></ext></extLst></bk></futureMetadata>");
    let value = format!(
        "<bk{xmlns}><rc t=\"{}\" v=\"0\"/></bk>",
        type_entries.len() + 1
    );
    if tree[root].empty {
        let mut reader = quick_xml::Reader::from_str(&xml[tree[root].start..tree[root].head_end]);
        let quick_xml::events::Event::Empty(head) = reader.read_event()? else {
            return Ok(None);
        };
        let head = crate::patch::element_head(&head)?;
        let text = format!("{head}<metadataTypes{xmlns} count=\"1\">{metadata_type}</metadataTypes>{future}<valueMetadata{xmlns} count=\"1\">{value}</valueMetadata></{}>", tree[root].qualified);
        return Ok(Some((
            apply(
                xml,
                vec![Splice {
                    start: tree[root].start,
                    end: tree[root].head_end,
                    text,
                }],
            ),
            vm,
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
        append(xml, &tree[index], blocks.len() + 1, &value, &mut splices)?;
    } else {
        inserts
            .entry(before(&["extLst"]))
            .or_default()
            .push_str(&format!(
                "<valueMetadata{xmlns} count=\"1\">{value}</valueMetadata>"
            ));
    }
    splices.extend(inserts.into_iter().map(|(start, text)| Splice {
        start,
        end: start,
        text,
    }));
    Ok(Some((apply(xml, splices), vm)))
}
