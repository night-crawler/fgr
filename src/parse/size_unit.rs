use crate::mk_filter_enum;

mk_filter_enum!(SizeUnit, SIZE_UNIT_ALIASES, [
    Byte: "B", "b",
    Kilobyte: "Kb", "K",
    Megabyte: "Mb", "M",
    Gigabyte: "Gb", "G",
    Terabyte: "Tb", "T"
]);

impl SizeUnit {
    pub const fn to_bytes(&self, value: u64) -> Option<u64> {
        value.checked_mul(match self {
            Self::Byte => 1,
            Self::Kilobyte => 1_000,
            Self::Megabyte => 1_000_000,
            Self::Gigabyte => 1_000_000_000,
            Self::Terabyte => 1_000_000_000_000,
        })
    }
}
