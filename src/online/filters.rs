//! The filters a source has for its searches, as the runner writes them. They go back in the same
//! shape, with what was chosen.

use serde::{Deserialize, Serialize};

/// How a list is sorted: by which of its values, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub index: usize,
    pub ascending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Filter {
    Header {
        name: String,
    },
    Separator {
        #[serde(default)]
        name: String,
    },
    Select {
        name: String,
        values: Vec<String>,
        state: usize,
    },
    Text {
        name: String,
        state: String,
    },
    #[serde(rename = "checkbox")]
    Check {
        name: String,
        state: bool,
    },
    /// 0 is either, 1 only those, 2 not those.
    #[serde(rename = "tristate")]
    Three {
        name: String,
        state: u8,
    },
    Group {
        name: String,
        filters: Vec<Filter>,
    },
    Sort {
        name: String,
        values: Vec<String>,
        state: Option<Order>,
    },
    /// Of a kind not known here. It is kept in its place, as filters go back by their places, and
    /// nothing is chosen in it.
    #[serde(other)]
    Unknown,
}

/// The filters of `json`, or none if they cannot be read.
pub fn read(json: &serde_json::Value) -> Vec<Filter> {
    serde_json::from_value(json.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn filters_go_back_as_they_came() {
        let json = json!([
            {"name": "Note", "type": "header"},
            {"name": "", "type": "separator"},
            {"name": "Status", "type": "select", "values": ["Any", "Ongoing"], "state": 0},
            {"name": "Author", "type": "text", "state": ""},
            {"name": "Genres", "type": "group", "filters": [
                {"name": "Action", "type": "tristate", "state": 0},
                {"name": "Adult", "type": "checkbox", "state": false},
            ]},
            {"name": "Sort", "type": "sort", "values": ["Name", "Views"],
             "state": {"index": 1, "ascending": false}},
            {"name": "New kind", "type": "slider", "state": 3},
        ]);
        let mut filters = read(&json);
        assert_eq!(filters.len(), 7);
        assert_eq!(filters[6], Filter::Unknown, "kept in its place");
        if let Filter::Group { filters, .. } = &mut filters[4] {
            filters[0] = Filter::Three {
                name: "Action".into(),
                state: 1,
            };
        }
        let back = serde_json::to_value(&filters).unwrap();
        assert_eq!(back[4]["filters"][0]["state"], 1);
        assert_eq!(back[5]["state"], json!({"index": 1, "ascending": false}));
        assert_eq!(back[2], json[2]);
    }
}
