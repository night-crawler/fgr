use nnf::parse_tree::ExpressionNode;
use nnf::{e_and, e_leaf, e_not, e_or};
use nom::bytes::complete::tag;
use nom::character::complete::char;
use nom::combinator::opt;
use nom::error::{Error, ErrorKind};
use nom::multi::many0_count;
use nom::{IResult, Parser as _};

use crate::errors::GenericError;
use crate::parse::filter::Filter;
use crate::parse::primitives::parse_attribute_name;
use crate::parse::traits::GenericParser as _;
use crate::parse::util::ws;

pub mod attribute_token;
pub mod comparison;
pub mod file_type;
pub mod filter;
pub mod match_pattern;
pub mod primitives;
pub mod size_unit;
pub mod time_unit;
pub mod traits;
pub mod util;

fn parse_attribute(input: &str) -> IResult<&str, ExpressionNode<Filter>> {
    let (input, attribute) = parse_attribute_name(input)?;
    let (input, filter) = attribute.parse(input)?;

    Ok((input, e_leaf!(filter)))
}

const MAX_NESTING: usize = 16;
const MAX_OPERANDS: usize = 64;

struct QueryParser {
    remaining_operands: usize,
}

impl QueryParser {
    fn parse_operand<'a>(
        &mut self,
        input: &'a str,
        depth: usize,
    ) -> IResult<&'a str, ExpressionNode<Filter>> {
        self.remaining_operands = self
            .remaining_operands
            .checked_sub(1)
            .ok_or_else(|| nom::Err::Failure(Error::new(input, ErrorKind::TooLarge)))?;

        let (input, not_count) = many0_count(ws(tag("not"))).parse(input)?;
        let (input, opening) = opt(ws(char('('))).parse(input)?;
        let (input, operand) = if opening.is_some() {
            if depth >= MAX_NESTING {
                return Err(nom::Err::Failure(Error::new(input, ErrorKind::TooLarge)));
            }
            let (input, expression) = self.parse_or(input, depth + 1)?;
            let (input, _) = ws(char(')')).parse(input)?;
            (input, expression)
        } else {
            parse_attribute(input)?
        };

        Ok((input, if not_count.is_multiple_of(2) { operand } else { e_not!(operand) }))
    }

    fn parse_or<'a>(
        &mut self,
        input: &'a str,
        depth: usize,
    ) -> IResult<&'a str, ExpressionNode<Filter>> {
        let (mut input, mut left) = self.parse_and(input, depth)?;
        while let (rest, Some(_)) = opt(ws(tag("or"))).parse(input)? {
            let (tail, right) = self.parse_and(rest, depth)?;
            left = e_or!(left, right);
            input = tail;
        }
        Ok((input, left))
    }

    fn parse_and<'a>(
        &mut self,
        input: &'a str,
        depth: usize,
    ) -> IResult<&'a str, ExpressionNode<Filter>> {
        let (mut input, mut left) = self.parse_operand(input, depth)?;
        while let (rest, Some(_)) = opt(ws(tag("and"))).parse(input)? {
            let (tail, right) = self.parse_operand(rest, depth)?;
            left = e_and!(left, right);
            input = tail;
        }
        Ok((input, left))
    }
}

pub fn query(input: &str) -> Result<ExpressionNode<Filter>, GenericError> {
    let mut parser = QueryParser { remaining_operands: MAX_OPERANDS };
    let (remainder, expression) = parser.parse_or(input, 0).map_err(|err| match err {
        nom::Err::Failure(error) if error.code == ErrorKind::TooLarge => {
            GenericError::NomError(format!(
                "query exceeds {MAX_NESTING} nested groups or {MAX_OPERANDS} operands"
            ))
        }
        other => other.into(),
    })?;
    if !remainder.trim().is_empty() {
        return Err(GenericError::SomeTokensWereNotParsed(remainder.to_owned()));
    }

    Ok(expression)
}

#[cfg(test)]
mod test {
    use chrono::Duration;
    use regex::Regex;

    use crate::parse::comparison::Comparison;
    use crate::parse::file_type::FileType;
    use crate::parse::filter::{Filter, RelativeTime};

    use super::*;

    #[test]
    fn size() {
        assert_eq!(
            parse_attribute("size <= 1 B"),
            Ok(("", e_leaf!(Filter::Size { value: 1, comparison: Comparison::Lte })))
        );

        assert_eq!(
            parse_attribute(" size != 10B"),
            Ok(("", e_leaf!(Filter::Size { value: 10, comparison: Comparison::Neq })))
        );
    }

    #[test]
    fn time() {
        assert_eq!(
            parse_attribute("mtime <= now - 2d"),
            Ok((
                "",
                e_leaf!(Filter::ModificationTime {
                    value: RelativeTime::from_now(Duration::days(-2)).unwrap(),
                    comparison: Comparison::Lte,
                })
            ))
        );

        assert_eq!(
            parse_attribute("atime <= now - 2d"),
            Ok((
                "",
                e_leaf!(Filter::AccessTime {
                    value: RelativeTime::from_now(Duration::days(-2)).unwrap(),
                    comparison: Comparison::Lte,
                })
            ))
        );
    }

    #[test]
    fn name() {
        assert_eq!(
            parse_attribute("name = '.*sa mple*.json'"),
            Ok((
                "",
                e_leaf!(Filter::Name {
                    value: globset::Glob::new(".*sa mple*.json")
                        .unwrap()
                        .try_into()
                        .unwrap(),
                    comparison: Comparison::Eq,
                })
            ))
        );

        assert_eq!(
            parse_attribute("contains != r'пример.json' remainder"),
            Ok((
                " remainder",
                e_leaf!(Filter::Contains {
                    value: Regex::new("пример.json").unwrap().into(),
                    comparison: Comparison::Neq,
                })
            ))
        );
    }

    #[test]
    fn invalid_patterns_do_not_fall_back_to_bare_globs() {
        for query_text in [
            "name=",
            "(name=)",
            "name='unfinished",
            "name=i\"unfinished",
            "name=r'unfinished",
            "contains=ri\"unfinished",
            "name='['",
            "name=r'+'",
            "name=x and contains=ri'+'",
        ] {
            assert!(query(query_text).is_err(), "{query_text}");
        }
    }

    #[test]
    fn empty_quoted_patterns_are_valid() {
        for query_text in ["name=''", "name=i\"\"", "contains=r''", "contains=ri\"\""] {
            assert!(query(query_text).is_ok(), "{query_text}");
        }
    }

    #[test]
    fn nesting_is_bounded() {
        let at_limit =
            format!("{}size=1B{}", "(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
        assert!(query(&at_limit).is_ok());
        assert!(query(&format!("({at_limit})")).is_err());
    }

    #[test]
    fn operands_are_bounded() {
        let at_limit = format!("{}size=1B", "size=1B and ".repeat(MAX_OPERANDS - 1));
        assert!(query(&at_limit).is_ok());
        assert!(query(&format!("{at_limit} or size=1B")).is_err());
        assert!(query(&format!("({at_limit})")).is_err());
    }

    #[test]
    fn repeated_negations_collapse() {
        let even = format!("{}size=1B", "not ".repeat(512));
        assert_eq!(query(&even).unwrap(), query("size=1B").unwrap());
        assert_eq!(query(&format!("not {even}")).unwrap(), query("not size=1B").unwrap());
    }

    #[test]
    fn and_binds_more_tightly_than_or() {
        assert_eq!(
            query("size=1B or size=2B and not size=3B").unwrap(),
            query("size=1B or (size=2B and (not size=3B))").unwrap()
        );
    }

    #[test]
    fn depth() {
        assert_eq!(
            parse_attribute("depth != 2"),
            Ok(("", e_leaf!(Filter::Depth { value: 2, comparison: Comparison::Neq })))
        );
    }

    #[test]
    fn file_type() {
        assert_eq!(
            parse_attribute("type != vid"),
            Ok((
                "",
                e_leaf!(Filter::Type {
                    value: FileType::Video,
                    comparison: Comparison::Neq,
                })
            ))
        );
    }

    #[test]
    fn parse_sample_1() {
        let input = "name = aaaa and mtime <= now - 1d and size <= 1B and not (not type = vid and size >= 2B or size != 3B) or size = 4B";
        let result = query(input);

        assert!(result.is_ok());
    }

    #[test]
    fn parse_sample_2() {
        let input = "name = .*sample.*' and not (name = '.*.xml' or name = '.*.html')";
        let result = query(input);
        assert!(result.is_ok());
    }

    #[test]
    fn parse_sample_3() {
        let input = "name=*s* and perm=777 or (name=*rs and contains = *birth*)";
        let result = query(input);
        assert!(result.is_ok());
    }

    #[test]
    fn parse_sample_4() {
        let input = "name=*s* and perm=777 or (   name=*rs and contains = *birth*  )";
        let result = query(input);
        assert!(result.is_ok());
    }
}
