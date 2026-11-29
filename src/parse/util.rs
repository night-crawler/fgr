use nom::bytes::complete::take_while1;
use nom::character::complete::multispace0;
use nom::combinator::map_opt;
use nom::sequence::delimited;
use nom::{IResult, Parser};

use crate::parse::traits::AliasExt;

pub fn parse_enum_alias<Q: AliasExt>(input: &str) -> IResult<&str, Q> {
    map_opt(take_while1(char::is_alphanumeric), Q::from_alias).parse(input)
}

pub fn ws<'a, F>(inner: F) -> impl Parser<&'a str, Output = F::Output, Error = F::Error>
where
    F: Parser<&'a str>,
{
    delimited(multispace0, inner, multispace0)
}
