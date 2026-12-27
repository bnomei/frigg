//! Shared helper for grouping stored projection rows.

use crate::storage::PathAnchorSketchProjection;

pub(super) fn group_anchor_sketches_by_path(
    rows: Vec<PathAnchorSketchProjection>,
) -> std::collections::BTreeMap<String, Vec<PathAnchorSketchProjection>> {
    let mut grouped = std::collections::BTreeMap::<String, Vec<PathAnchorSketchProjection>>::new();
    for row in rows {
        grouped.entry(row.path.clone()).or_default().push(row);
    }
    for anchors in grouped.values_mut() {
        anchors.sort_by(|left, right| {
            left.anchor_rank
                .cmp(&right.anchor_rank)
                .then(left.line.cmp(&right.line))
        });
    }
    grouped
}
