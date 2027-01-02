use crate::shared::api::Manual;
use std::collections::BTreeMap;

/// Groups stops, given by their places in the manual, by their columns on the console: from the
/// player outwards. Those that the console doesn't draw in columns come last.
pub fn to_columns(manual: &Manual, stops: Vec<usize>) -> Vec<Vec<usize>> {
    let mut columns: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for at in stops {
        let column = manual.stops[at].column.unwrap_or(u16::MAX);
        columns.entry(column).or_default().push(at);
    }
    columns.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn columns_go_from_the_player_outwards() {
        let stop = |column: Option<u16>| {
            json!({ "index": 0, "id": "", "name": "", "short_name": null, "column": column,
                "is_key_noise": false, "active": false, "binding": null })
        };
        let manual: Manual = serde_json::from_value(json!({
            "index": 0, "id": "", "name": "", "short_name": "", "is_pedal": false, "is_added": false, "picked_stops": [], "first_note": 36, "key_count": 61,
            "channel": null, "keyboard": null, "couplers": [], "tremulants": [], "divisionals": [],
            "held_keys": [], "stops": [stop(Some(1)), stop(None), stop(Some(0)), stop(Some(1))]
        }))
        .unwrap();
        assert_eq!(
            to_columns(&manual, vec![0, 1, 2, 3]),
            [vec![2], vec![0, 3], vec![1]]
        );
        assert!(to_columns(&manual, vec![]).is_empty());
    }
}
