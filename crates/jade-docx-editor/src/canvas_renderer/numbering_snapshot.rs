use jade_docx_reader::numbering::{AbstractNum, NumberingInstance, NumberingPart};
use std::collections::HashMap;
use std::hash::Hash;

/// Refresh an exclusively owned renderer snapshot and share abstract levels.
pub(super) fn refresh(cached: &mut NumberingPart, incoming: &NumberingPart) {
    let NumberingPart {
        abstract_nums,
        numbering_instances,
        picture_bullets,
    } = incoming;
    refresh_map(&mut cached.abstract_nums, abstract_nums, refresh_abstract);
    refresh_map(
        &mut cached.numbering_instances,
        numbering_instances,
        refresh_instance,
    );
    refresh_map(
        &mut cached.picture_bullets,
        picture_bullets,
        Clone::clone_from,
    );
}

fn refresh_map<K: Clone + Eq + Hash, V: Clone>(
    cached: &mut HashMap<K, V>,
    incoming: &HashMap<K, V>,
    refresh_value: fn(&mut V, &V),
) {
    // Keep the source's iteration order as well as its entries. Rebuilding a
    // map by insertion can reorder ambiguous definitions relative to a clone.
    if cached.len() == incoming.len() && cached.keys().eq(incoming.keys()) {
        for (cached, incoming) in cached.values_mut().zip(incoming.values()) {
            refresh_value(cached, incoming);
        }
    } else {
        cached.clone_from(incoming);
    }
}

fn refresh_abstract(cached: &mut AbstractNum, incoming: &AbstractNum) {
    let AbstractNum { id, levels, preset } = incoming;
    cached.id.clone_from(id);
    cached.preset = *preset;
    cached.levels.clone_from(levels);
}

fn refresh_instance(cached: &mut NumberingInstance, incoming: &NumberingInstance) {
    // The derived clone_from replaces the instance, allocating new strings.
    // Refresh each field to reuse storage while retaining the override order.
    let NumberingInstance {
        id,
        abstract_num_id,
        overrides,
    } = incoming;
    cached.id.clone_from(id);
    cached.abstract_num_id.clone_from(abstract_num_id);
    cached.overrides.clone_from(overrides);
}
