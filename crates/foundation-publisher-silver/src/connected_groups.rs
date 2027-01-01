//! The connected groups of a graph given by its edges, by petgraph's union-find.
//!
//! The one place the publisher groups nodes that a chain of links joins: the 시군구 whose rows one
//! real transaction build reads together (`real_transaction_versions_stage::readers`) and the 시도
//! one registry advance reads together (`parcel_registry_stage::advance_groups`). Each wrote its own
//! union-find over a map of names until 2026-12-15.

use std::collections::{BTreeMap, BTreeSet};

use petgraph::unionfind::UnionFind;

/// The connected groups of `nodes` and the ends of `edges` under `edges`, each in name order.
/// A node no edge touches is a group of its own; the groups come in no set order.
#[must_use]
pub fn connected_groups<'a>(
    nodes: impl IntoIterator<Item = &'a str>,
    edges: &'a [(String, String)],
) -> Vec<BTreeSet<String>> {
    let named: BTreeSet<&str> = nodes
        .into_iter()
        .chain(edges.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]))
        .collect();
    let index: BTreeMap<&str, usize> = named
        .iter()
        .enumerate()
        .map(|(at, node)| (*node, at))
        .collect();
    let mut sets = UnionFind::<usize>::new(index.len());
    for (a, b) in edges {
        sets.union(index[a.as_str()], index[b.as_str()]);
    }
    let labels = sets.into_labeling();
    let mut groups: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    for (node, at) in &index {
        groups
            .entry(labels[*at])
            .or_default()
            .insert((*node).to_owned());
    }
    groups.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(a: &str, b: &str) -> (String, String) {
        (a.to_owned(), b.to_owned())
    }

    fn group(members: &[&str]) -> BTreeSet<String> {
        members.iter().map(|member| (*member).to_owned()).collect()
    }

    #[test]
    fn a_chain_of_links_is_one_group_and_a_lone_node_its_own() {
        let edges = [edge("a", "b"), edge("c", "b"), edge("d", "e")];
        let mut groups = connected_groups(["f", "a"], &edges);
        groups.sort();
        assert_eq!(
            groups,
            vec![group(&["a", "b", "c"]), group(&["d", "e"]), group(&["f"])]
        );
    }

    #[test]
    fn no_nodes_and_no_edges_is_no_group() {
        assert!(connected_groups([], &[]).is_empty());
    }
}
