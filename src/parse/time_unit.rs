use chrono::Duration;

use crate::mk_filter_enum;

mk_filter_enum!(TimeUnit, TIME_UNIT_ALIASES, [
    Second: "s", "secs",
    Minute: "m", "min", "mins", "minute",
    Hour: "h", "hour",
    Day: "d", "day"
]);

impl TimeUnit {
    pub const fn to_duration(&self, value: i64) -> Option<Duration> {
        match self {
            Self::Second => Duration::try_seconds(value),
            Self::Minute => Duration::try_minutes(value),
            Self::Hour => Duration::try_hours(value),
            Self::Day => Duration::try_days(value),
        }
    }
}
