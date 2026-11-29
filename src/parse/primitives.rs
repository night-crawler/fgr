use std::str::FromStr as _;

use chrono::Duration;
use globset::GlobBuilder;
use itertools::Itertools as _;
use nom::branch::alt;
use nom::bytes::complete::{tag, take_while};
use nom::character::complete::{char, one_of};
use nom::combinator::{cut, map_opt, map_res, opt, recognize};
use nom::error::{Error, ErrorKind, FromExternalError as _};
use nom::sequence::{delimited, preceded};
use nom::{IResult, Parser as _};
use regex::RegexBuilder;

use crate::parse::attribute_token::AttributeToken;
use crate::parse::comparison::Comparison;
use crate::parse::file_type::FileType;
use crate::parse::match_pattern::MatchPattern;
use crate::parse::size_unit::SizeUnit;
use crate::parse::time_unit::TimeUnit;
use crate::parse::util::{parse_enum_alias, ws};

const SINGLE_QUOTE_CHAR: char = '\'';
const SINGLE_QUOTE_BYTE: u8 = b'\'';

const DOUBLE_QUOTE_CHAR: char = '"';
const DOUBLE_QUOTE_BYTE: u8 = b'"';

const BACK_SLASH_BYTE: u8 = b'\\';

fn parse_decimal(input: &str) -> IResult<&str, u64> {
    let mut value = 0_u64;
    let mut len = 0;
    for byte in input.bytes() {
        match byte {
            b'0'..=b'9' => {
                value = value
                    .checked_mul(10)
                    .and_then(|n| n.checked_add(u64::from(byte - b'0')))
                    .ok_or_else(|| {
                        nom::Err::Error(Error::new(input, ErrorKind::MapRes))
                    })?;
            }
            b'_' if len > 0 => {}
            _ => break,
        }
        len += 1;
    }
    if len == 0 {
        return Err(nom::Err::Error(Error::new(input, ErrorKind::Digit)));
    }
    Ok((&input[len..], value))
}

pub fn parse_positive_number(input: &str) -> IResult<&str, u64> {
    preceded(opt(char('+')), parse_decimal).parse(input)
}

pub fn parse_negative_number(input: &str) -> IResult<&str, isize> {
    map_res(preceded(char('-'), parse_positive_number), |n| {
        isize::try_from(-i128::from(n))
    })
    .parse(input)
}

#[rustfmt::skip]
pub fn parse_comparison(input: &str) -> IResult<&str, Comparison> {
    let ops = (
        tag("<="),
        tag(">="),
        tag("!="),
        tag("<"),
        tag(">"),
        tag("="),
    );

    map_res(
        ws(recognize(alt(ops))),
        Comparison::try_from,
    ).parse(input)
}

fn parse_signed_delta(input: &str) -> IResult<&str, Duration> {
    let (input, sign) = ws(one_of("+-")).parse(input)?;
    cut(map_opt((parse_positive_number, parse_time_unit), move |(number, unit)| {
        let number = i64::try_from(number).ok()?;
        unit.to_duration(if sign == '-' { -number } else { number })
    }))
    .parse(input)
}

pub fn parse_duration(input: &str) -> IResult<&str, Duration> {
    let (input, _) = ws(tag("now")).parse(input)?;
    let (input, duration) = opt(parse_signed_delta).parse(input)?;
    let duration = duration.unwrap_or_default();

    Ok((input, duration))
}

pub fn parse_size_unit(input: &str) -> IResult<&str, SizeUnit> {
    map_res(ws(parse_enum_alias::<SizeUnit>()), SizeUnit::from_str).parse(input)
}

pub fn parse_time_unit(input: &str) -> IResult<&str, TimeUnit> {
    map_res(ws(parse_enum_alias::<TimeUnit>()), TimeUnit::from_str).parse(input)
}

pub fn parse_file_type(input: &str) -> IResult<&str, FileType> {
    map_res(ws(parse_enum_alias::<FileType>()), FileType::from_str).parse(input)
}

pub fn parse_attribute_name(input: &str) -> IResult<&str, AttributeToken> {
    map_res(ws(parse_enum_alias::<AttributeToken>()), AttributeToken::from_str)
        .parse(input)
}

pub fn parse_first_non_escaped_quote(
    quote: u8,
) -> impl FnMut(&str) -> IResult<&str, &str> {
    move |input: &str| {
        let bytes = input.as_bytes();

        for (index, (&left, &right)) in bytes.iter().tuple_windows().enumerate() {
            if right == quote && left != BACK_SLASH_BYTE {
                return Ok((&input[index + 1..], &input[..index + 1]));
            }
        }

        Ok(("", input))
    }
}

pub fn parse_quote_escaped_string(input: &str) -> IResult<&str, &str> {
    let single_quote = delimited(
        char(SINGLE_QUOTE_CHAR),
        parse_first_non_escaped_quote(SINGLE_QUOTE_BYTE),
        char(SINGLE_QUOTE_CHAR),
    );
    let double_quote = delimited(
        char(DOUBLE_QUOTE_CHAR),
        parse_first_non_escaped_quote(DOUBLE_QUOTE_BYTE),
        char(DOUBLE_QUOTE_CHAR),
    );

    alt((single_quote, double_quote)).parse(input)
}

pub fn parse_pattern_till_first_space(input: &str) -> IResult<&str, (bool, &str)> {
    let (input, pattern) =
        take_while(|ch: char| !ch.is_whitespace() && !"()".contains(ch))(input)?;

    Ok((input, (false, pattern)))
}

pub fn parse_glob_pattern(input: &str) -> IResult<&str, MatchPattern> {
    let (input, (ignore_case, pattern)) =
        alt((parse_ignore_case_quote_escaped_string, parse_pattern_till_first_space))
            .parse(input)?;

    match GlobBuilder::new(pattern).case_insensitive(ignore_case).build() {
        Ok(glob) => Ok((input, glob.into())),
        Err(err) => Err(nom::Err::Error(nom::error::Error::from_external_error(
            input,
            ErrorKind::Alt,
            err,
        ))),
    }
}

pub fn parse_ignore_case_quote_escaped_string(
    input: &str,
) -> IResult<&str, (bool, &str)> {
    let (input, (ignore_case, pattern)) =
        (opt(char('i')), parse_quote_escaped_string).parse(input)?;

    Ok((input, (ignore_case.is_some(), pattern)))
}

pub fn parse_regex_pattern(input: &str) -> IResult<&str, MatchPattern> {
    let (input, (ignore_case, pattern)) =
        preceded(char('r'), parse_ignore_case_quote_escaped_string).parse(input)?;
    compile_regex(input, ignore_case, pattern)
}

pub fn parse_pattern(input: &str) -> IResult<&str, MatchPattern> {
    alt((parse_regex_pattern, parse_glob_pattern)).parse(input)
}

fn compile_regex<'a>(
    input: &'a str,
    ignore_case: bool,
    pattern: &str,
) -> IResult<&'a str, MatchPattern> {
    match RegexBuilder::new(pattern).case_insensitive(ignore_case).build() {
        Ok(rx) => Ok((input, MatchPattern::Regex(rx))),
        Err(err) => Err(nom::Err::Error(nom::error::Error::from_external_error(
            input,
            ErrorKind::Alt,
            err,
        ))),
    }
}

#[cfg(test)]
mod test_primitives {
    use globset::Glob;
    use regex::Regex;

    use super::*;

    #[test]
    fn number() {
        assert_eq!(parse_negative_number("-12_3_ "), Ok((" ", -123)));
        assert_eq!(parse_positive_number("12_3_ "), Ok((" ", 123)));
        assert_eq!(parse_negative_number(&isize::MIN.to_string()), Ok(("", isize::MIN)));
        let below_min = isize::MIN.unsigned_abs() + 1;
        assert!(parse_negative_number(&format!("-{below_min}")).is_err());
    }

    #[test]
    fn comparison() {
        assert_eq!(parse_comparison("<=<="), Ok(("<=", Comparison::Lte)));
        assert_eq!(parse_comparison("<"), Ok(("", Comparison::Lt)));
        assert_eq!(parse_comparison(">="), Ok(("", Comparison::Gte)));
        assert_eq!(parse_comparison(">"), Ok(("", Comparison::Gt)));
        assert_eq!(parse_comparison("="), Ok(("", Comparison::Eq)));
        assert_eq!(parse_comparison("!="), Ok(("", Comparison::Neq)));
    }

    #[test]
    fn time_unit() {
        assert_eq!(parse_time_unit("minute"), Ok(("", TimeUnit::Minute)));
        assert!(parse_time_unit("minu").is_err());
    }

    #[test]
    fn size_unit() {
        assert_eq!(parse_size_unit("Kb"), Ok(("", SizeUnit::Kilobyte)));
        assert!(parse_size_unit("k").is_err());

        assert_eq!(parse_size_unit("B"), Ok(("", SizeUnit::Byte)));
    }

    #[test]
    fn attribute_name() {
        assert_eq!(parse_attribute_name("size"), Ok(("", AttributeToken::Size)));
        assert!(parse_attribute_name("s").is_err());
    }

    #[test]
    fn duration() {
        assert_eq!(parse_duration("now - 1d"), Ok(("", Duration::days(-1))));
        assert_eq!(parse_duration("now"), Ok(("", Duration::days(0))));
        for (unit, scale) in [("s", 1), ("m", 60), ("h", 3600), ("d", 86400)] {
            let max = Duration::MAX.num_seconds() / scale;
            for sign in [-1, 1] {
                let limit = sign * max;
                assert_eq!(
                    parse_duration(&format!("now {limit:+}{unit}")),
                    Ok(("", Duration::seconds(limit * scale)))
                );
                let overflow = limit + sign;
                assert!(parse_duration(&format!("now {overflow:+}{unit}")).is_err());
            }
        }
        assert!(parse_duration("now +18446744073709551615s").is_err());
    }

    #[test]
    fn glob_pattern() {
        fn g(pattern: &str) -> MatchPattern {
            MatchPattern::Glob(Glob::new(pattern).unwrap().compile_matcher())
        }

        assert_eq!(
            parse_glob_pattern(r"'привет sample\'.jsoon' lol"),
            Ok((" lol", g(r"привет sample\'.jsoon")))
        );

        assert_eq!(parse_glob_pattern(r"'json'"), Ok(("", g("json"))));

        assert_eq!(parse_glob_pattern(r"' '"), Ok(("", g(" "))));

        assert_eq!(parse_glob_pattern(r"'\''"), Ok(("", g(r"\'"))));

        assert_eq!(parse_glob_pattern(r"sample?*="), Ok(("", g("sample?*="))));

        assert_eq!(parse_glob_pattern("\"a json\""), Ok(("", g("a json"))));
    }

    #[test]
    fn case_insensitive_glob() {
        fn g(pattern: &str) -> MatchPattern {
            GlobBuilder::new(pattern).case_insensitive(true).build().unwrap().into()
        }

        assert_eq!(parse_glob_pattern(r"i'sample?*='"), Ok(("", g("sample?*="))));
    }

    #[test]
    fn regex_pattern() {
        fn r(pattern: &str) -> MatchPattern {
            MatchPattern::Regex(Regex::new(pattern).unwrap())
        }

        assert_eq!(
            parse_regex_pattern(r"r'sample.+привет.+'"),
            Ok(("", r(r"sample.+привет.+")))
        );

        assert_eq!(parse_regex_pattern(r##"r"sample.+""##), Ok(("", r(r"sample.+"))));
    }

    #[test]
    fn case_insensitive_regex() {
        fn r(pattern: &str) -> MatchPattern {
            RegexBuilder::new(pattern).case_insensitive(true).build().unwrap().into()
        }

        assert_eq!(parse_regex_pattern(r"ri'sample'"), Ok(("", r(r"sample"))));
    }

    #[test]
    fn pattern_till_first_space() {
        assert_eq!(parse_pattern_till_first_space("sample"), Ok(("", (false, "sample"))));
    }
}
