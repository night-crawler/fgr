use std::collections::BTreeMap;
use std::fs::Permissions;
use std::os::unix::prelude::PermissionsExt as _;

use chrono::Duration;
use lazy_static::lazy_static;
use nom::character::complete::{alphanumeric1, digit1};
use nom::combinator::{map_opt, map_res};
use nom::error::ErrorKind;
use nom::{IResult, Parser as _};
use uzers::{Groups as _, Users as _, UsersCache};

use crate::parse::comparison::Comparison;
use crate::parse::filter::Filter;
use crate::parse::match_pattern::MatchPattern;
use crate::parse::primitives::{
    parse_comparison, parse_duration, parse_file_type, parse_pattern,
    parse_positive_number, parse_size_unit,
};
use crate::parse::traits::GenericParser;
use crate::parse::util::{prepare_enum_map, ws};
use crate::{GenericError, mk_filter_enum};

lazy_static! {
    static ref SORTED_IDENTIFIERS: BTreeMap<&'static str, &'static str> =
        prepare_enum_map::<AttributeToken>();
}

thread_local! {
    static USERS: UsersCache = UsersCache::new();
}

#[cfg(not(test))]
mk_filter_enum!(AttributeToken, ATTRIBUTE_TOKEN_ALIASES, [
    Name: "name",
    ModificationTime: "mtime",
    AccessTime: "atime",
    Size: "size",
    Extension: "ext", "extension",
    Contains: "contains",
    Depth: "depth",
    Permissions: "permissions", "perms", "perm",
    Group: "group",
    User: "user",
    Type: "type"
]);

#[cfg(test)]
mk_filter_enum!(AttributeToken, ATTRIBUTE_TOKEN_ALIASES, [
    Name: "name",
    ModificationTime: "mtime",
    AccessTime: "atime",
    Size: "size",
    Extension: "ext", "extension",
    Contains: "contains",
    Depth: "depth",
    Permissions: "permissions", "perms", "perm",
    Group: "group",
    User: "user",
    Type: "type",
    Bool: "bool"
]);

fn parse_comparison_and_pattern(
    input: &str,
) -> IResult<&str, (Comparison, MatchPattern)> {
    let (input, comparison) = parse_comparison(input)?;
    let (input, pattern) = parse_pattern(input)?;

    Ok((input, (comparison, pattern)))
}

fn parse_comparison_and_duration(input: &str) -> IResult<&str, (Comparison, Duration)> {
    let (input, comparison) = parse_comparison(input)?;
    let (input, duration) = parse_duration(input)?;

    Ok((input, (comparison, duration)))
}

fn filter_eq_neq(input: &str, comparison: Comparison) -> IResult<&str, Comparison> {
    if comparison != Comparison::Eq && comparison != Comparison::Neq {
        return Err(nom::Err::Failure(nom::error::Error::new(input, ErrorKind::Fail)));
    }
    Ok((input, comparison))
}

fn get_user(name: &str) -> Result<u32, GenericError> {
    USERS
        .with(|users| users.get_user_by_name(name).map(|user| user.uid()))
        .ok_or_else(|| GenericError::WrongTokenType(name.to_owned()))
}

fn get_group(name: &str) -> Result<u32, GenericError> {
    USERS
        .with(|users| users.get_group_by_name(name).map(|group| group.gid()))
        .ok_or_else(|| GenericError::WrongTokenType(name.to_owned()))
}

fn parse_user_or_group(
    f: fn(&str) -> Result<u32, GenericError>,
) -> impl FnMut(&str) -> IResult<&str, u32> {
    move |input: &str| {
        if input.starts_with(|ch: char| ch.is_ascii_digit() || ch == '+') {
            map_res(parse_positive_number, u32::try_from).parse(input)
        } else {
            map_res(alphanumeric1, f).parse(input)
        }
    }
}

impl GenericParser for AttributeToken {
    fn parse(self, input: &str) -> IResult<&str, Filter> {
        Ok(match self {
            Self::Name => {
                let (input, (comparison, pattern)) = parse_comparison_and_pattern(input)?;
                let (input, comparison) = filter_eq_neq(input, comparison)?;

                (input, Filter::Name { value: pattern, comparison })
            }
            Self::Extension => {
                let (input, (comparison, pattern)) = parse_comparison_and_pattern(input)?;
                let (input, comparison) = filter_eq_neq(input, comparison)?;

                (input, Filter::Extension { value: pattern, comparison })
            }
            Self::Contains => {
                let (input, (comparison, pattern)) = parse_comparison_and_pattern(input)?;
                let (input, comparison) = filter_eq_neq(input, comparison)?;

                (input, Filter::Contains { value: pattern, comparison })
            }
            Self::Group => {
                let (input, comparison) = parse_comparison(input)?;
                let (input, value) = parse_user_or_group(get_group)(input)?;

                (input, Filter::User { comparison, value })
            }
            Self::User => {
                let (input, comparison) = parse_comparison(input)?;
                let (input, value) = parse_user_or_group(get_user)(input)?;

                (input, Filter::User { comparison, value })
            }

            Self::AccessTime => {
                let (input, (comparison, duration)) =
                    parse_comparison_and_duration(input)?;
                (input, Filter::AccessTime { value: duration, comparison })
            }
            Self::ModificationTime => {
                let (input, (comparison, duration)) =
                    parse_comparison_and_duration(input)?;
                (input, Filter::ModificationTime { value: duration, comparison })
            }
            Self::Size => {
                let (input, comparison) = parse_comparison(input)?;
                let (input, value) = map_opt(
                    (parse_positive_number, parse_size_unit),
                    |(number, unit)| unit.to_bytes(number),
                )
                .parse(input)?;

                (input, Filter::Size { value, comparison })
            }
            Self::Depth => {
                let (input, comparison) = parse_comparison(input)?;
                let (input, value) =
                    ws(map_res(parse_positive_number, usize::try_from)).parse(input)?;

                (input, Filter::Depth { value, comparison })
            }
            Self::Permissions => {
                let (input, comparison) = parse_comparison(input)?;

                let (input, mode) =
                    map_res(ws(digit1), |value| u32::from_str_radix(value, 8))
                        .parse(input)?;

                let value = Permissions::from_mode(mode);

                (input, Filter::Permissions { value, comparison })
            }
            Self::Type => {
                let (input, comparison) = parse_comparison(input)?;
                let (input, value) = ws(parse_file_type).parse(input)?;

                (input, Filter::Type { value, comparison })
            }

            #[cfg(test)]
            Self::Bool => {
                use nom::branch::alt;
                use nom::bytes::complete::tag;

                let (input, comparison) = parse_comparison(input)?;
                let (input, value) = ws(alt((tag("true"), tag("false")))).parse(input)?;

                let value = value == "true";

                (input, Filter::Bool { value, comparison })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_owner_ids() {
        assert_eq!(
            AttributeToken::User.parse("=+4_294_967_295"),
            Ok(("", Filter::User { comparison: Comparison::Eq, value: u32::MAX }))
        );
        for attribute in [AttributeToken::User, AttributeToken::Group] {
            assert!(attribute.parse("=4_294_967_296").is_err());
        }
    }

    #[test]
    fn size_limits() {
        for (unit, scale) in [
            ("B", 1_u64),
            ("K", 1_000),
            ("M", 1_000_000),
            ("G", 1_000_000_000),
            ("T", 1_000_000_000_000),
        ] {
            let max = u64::MAX / scale;
            let overflow = u128::from(max) + 1;
            assert_eq!(
                AttributeToken::Size.parse(&format!("={max} {unit}")),
                Ok(("", Filter::Size { comparison: Comparison::Eq, value: max * scale }))
            );
            assert!(AttributeToken::Size.parse(&format!("={overflow} {unit}")).is_err());
        }
    }

    #[test]
    fn depth_limits() {
        let max = usize::MAX;
        let overflow = max as u128 + 1;
        assert_eq!(
            AttributeToken::Depth.parse(&format!("={max}")),
            Ok(("", Filter::Depth { comparison: Comparison::Eq, value: max }))
        );
        assert!(AttributeToken::Depth.parse(&format!("={overflow}")).is_err());
    }
}
