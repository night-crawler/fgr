use nom::IResult;

use crate::parse::filter::Filter;

pub trait AliasExt: Sized {
    fn from_alias(alias: &str) -> Option<Self>;
}

pub trait GenericParser {
    fn parse(self, input: &str) -> IResult<&str, Filter>;
}
