use chrono::Duration;
use globset::GlobBuilder;
use nom::branch::alt;
use nom::bytes::complete::{tag, take_while1};
use nom::character::complete::{char, one_of};
use nom::combinator::{cut, map_opt, map_res, opt, recognize};
use nom::error::{Error, ErrorKind};
use nom::sequence::preceded;
use nom::{IResult, Parser as _};
use regex::RegexBuilder;

use crate::parse::attribute_token::AttributeToken;
use crate::parse::comparison::Comparison;
use crate::parse::file_type::FileType;
use crate::parse::match_pattern::MatchPattern;
use crate::parse::size_unit::SizeUnit;
use crate::parse::time_unit::TimeUnit;
use crate::parse::util::{parse_enum_alias, ws};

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
    ws(parse_enum_alias::<SizeUnit>).parse(input)
}

pub fn parse_time_unit(input: &str) -> IResult<&str, TimeUnit> {
    ws(parse_enum_alias::<TimeUnit>).parse(input)
}

pub fn parse_file_type(input: &str) -> IResult<&str, FileType> {
    ws(parse_enum_alias::<FileType>).parse(input)
}

pub fn parse_attribute_name(input: &str) -> IResult<&str, AttributeToken> {
    ws(parse_enum_alias::<AttributeToken>).parse(input)
}

pub fn parse_quote_escaped_string(input: &str) -> IResult<&str, &str> {
    let (body, quote) = one_of("'\"").parse(input)?;
    let mut escaped = false;
    for (offset, ch) in body.char_indices() {
        if ch == quote && !escaped {
            return Ok((&body[offset + 1..], &body[..offset]));
        }
        escaped = ch == '\\' && !escaped;
    }
    // Once an opening quote is consumed, this cannot be a bare glob.
    Err(nom::Err::Failure(Error::new(input, ErrorKind::Escaped)))
}

pub fn parse_pattern_till_first_space(input: &str) -> IResult<&str, (bool, &str)> {
    let (input, pattern) =
        take_while1(|ch: char| !ch.is_whitespace() && !"()".contains(ch))(input)?;

    Ok((input, (false, pattern)))
}

pub fn parse_glob_pattern(input: &str) -> IResult<&str, MatchPattern> {
    let (input, (ignore_case, pattern)) =
        alt((parse_ignore_case_quote_escaped_string, parse_pattern_till_first_space))
            .parse(input)?;

    let glob = GlobBuilder::new(pattern)
        .case_insensitive(ignore_case)
        .build()
        .and_then(MatchPattern::try_from)
        .map_err(|_| nom::Err::Failure(Error::new(pattern, ErrorKind::MapRes)))?;
    Ok((input, glob))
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
    let regex = RegexBuilder::new(pattern)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|_| nom::Err::Failure(Error::new(pattern, ErrorKind::MapRes)))?;
    Ok((input, regex.into()))
}

pub fn parse_pattern(input: &str) -> IResult<&str, MatchPattern> {
    alt((parse_regex_pattern, parse_glob_pattern)).parse(input)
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
            MatchPattern::try_from(Glob::new(pattern).unwrap()).unwrap()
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
        assert_eq!(parse_glob_pattern("'' tail"), Ok((" tail", g(""))));
        assert_eq!(parse_glob_pattern(r"'a\\' tail"), Ok((" tail", g(r"a\\"))));
    }

    #[test]
    fn case_insensitive_glob() {
        let (rest, glob) = parse_glob_pattern(r"i'sample?*='").unwrap();
        assert_eq!(rest, "");
        assert_eq!(glob.to_string(), "sample?*=");
        assert!(glob.is_match("SAMPLE.json="));
        assert!(!glob.is_match("sample="));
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

    #[test]
    fn bare_glob_prefixes_are_not_modifiers() {
        for pattern in ["r", "i", "ri", "image*", "r*.rs", "rice"] {
            assert_eq!(
                parse_pattern(pattern),
                Ok(("", MatchPattern::try_from(Glob::new(pattern).unwrap()).unwrap()))
            );
        }
    }
}
