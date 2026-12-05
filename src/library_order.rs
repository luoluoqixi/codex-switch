use std::{
    cmp::Ordering,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LibraryOrder {
    #[default]
    NameAsc,
    NameDesc,
    ModifiedDesc,
    ModifiedAsc,
    CreatedDesc,
    CreatedAsc,
}

impl LibraryOrder {
    pub(crate) const ALL: [Self; 6] = [
        Self::NameAsc,
        Self::NameDesc,
        Self::ModifiedDesc,
        Self::ModifiedAsc,
        Self::CreatedDesc,
        Self::CreatedAsc,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::NameAsc => "nameAsc",
            Self::NameDesc => "nameDesc",
            Self::ModifiedDesc => "modifiedDesc",
            Self::ModifiedAsc => "modifiedAsc",
            Self::CreatedDesc => "createdDesc",
            Self::CreatedAsc => "createdAsc",
        }
    }

    pub(crate) fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|order| order.key() == key)
            .unwrap_or_default()
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NameAsc => crate::tr!("library_sort.name_asc"),
            Self::NameDesc => crate::tr!("library_sort.name_desc"),
            Self::ModifiedDesc => crate::tr!("library_sort.modified_desc"),
            Self::ModifiedAsc => crate::tr!("library_sort.modified_asc"),
            Self::CreatedDesc => crate::tr!("library_sort.created_desc"),
            Self::CreatedAsc => crate::tr!("library_sort.created_asc"),
        }
    }

    /// Key order: display name, stable identity, modification time, creation time.
    /// Zero denotes an unavailable timestamp and remains last in either direction.
    pub(crate) fn sort<T>(self, entries: &mut [T], key: impl Fn(&T) -> (&str, &str, u128, u128)) {
        entries.sort_by(|a, b| {
            let (an, ai, am, ac) = key(a);
            let (bn, bi, bm, bc) = key(b);
            let names = an.to_lowercase().cmp(&bn.to_lowercase());
            let times = |a, b, descending| match (a, b) {
                (0, 0) => Ordering::Equal,
                (0, _) => Ordering::Greater,
                (_, 0) => Ordering::Less,
                _ if descending => b.cmp(&a),
                _ => a.cmp(&b),
            };
            let order = match self {
                Self::NameAsc => names,
                Self::NameDesc => names.reverse(),
                Self::ModifiedDesc => times(am, bm, true),
                Self::ModifiedAsc => times(am, bm, false),
                Self::CreatedDesc => times(ac, bc, true),
                Self::CreatedAsc => times(ac, bc, false),
            };
            order.then(names).then_with(|| ai.cmp(bi))
        });
    }
}

pub(crate) fn timestamp(time: std::io::Result<SystemTime>) -> u128 {
    time.ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_orders_use_metadata_and_keep_missing_times_last() {
        let entries = [
            ("zebra", "z", 10, 30),
            ("Beta", "b", 30, 10),
            ("alpha", "a", 20, 20),
            ("Missing", "m", 0, 0),
        ];
        for (order, expected) in [
            (LibraryOrder::NameAsc, ["a", "b", "m", "z"]),
            (LibraryOrder::NameDesc, ["z", "m", "b", "a"]),
            (LibraryOrder::ModifiedDesc, ["b", "a", "z", "m"]),
            (LibraryOrder::ModifiedAsc, ["z", "a", "b", "m"]),
            (LibraryOrder::CreatedDesc, ["z", "a", "b", "m"]),
            (LibraryOrder::CreatedAsc, ["b", "a", "z", "m"]),
        ] {
            let mut actual = entries;
            order.sort(&mut actual, |entry| *entry);
            assert_eq!(actual.map(|entry| entry.1), expected, "{order:?}");
            assert_eq!(LibraryOrder::from_key(order.key()), order);
        }
        assert_eq!(LibraryOrder::from_key("unknown"), LibraryOrder::NameAsc);
    }

    #[test]
    fn equal_names_and_times_use_stable_identity() {
        for order in LibraryOrder::ALL {
            let mut entries = [("Same", "b", 10, 20), ("same", "a", 10, 20)];
            order.sort(&mut entries, |entry| *entry);
            assert_eq!(entries[0].1, "a");
        }
        assert_eq!(timestamp(Err(std::io::ErrorKind::Unsupported.into())), 0);
    }
}
