use std::fmt::{Debug, Display, Formatter};

#[derive(Clone)]
pub enum MatchPattern {
    Regex(regex::Regex),
    Glob { pattern: Box<str>, matcher: globset::GlobSet },
}

impl PartialEq<Self> for MatchPattern {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Regex(this), Self::Regex(other)) => this.as_str() == other.as_str(),
            (Self::Glob { pattern: this, .. }, Self::Glob { pattern: other, .. }) => {
                this == other
            }
            _ => false,
        }
    }
}

impl TryFrom<globset::Glob> for MatchPattern {
    type Error = globset::Error;

    fn try_from(glob: globset::Glob) -> Result<Self, Self::Error> {
        // Unlike Glob::compile_matcher, GlobSet propagates regex compilation errors.
        let matcher = globset::GlobSet::new([&glob])?;
        Ok(Self::Glob { pattern: glob.glob().into(), matcher })
    }
}

impl From<regex::Regex> for MatchPattern {
    fn from(r: regex::Regex) -> Self {
        Self::Regex(r)
    }
}

impl Eq for MatchPattern {}

impl Display for MatchPattern {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            MatchPattern::Regex(rx) => write!(f, "{}", rx.as_str()),
            MatchPattern::Glob { pattern, .. } => f.write_str(pattern),
        }
    }
}

impl Debug for MatchPattern {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self}")
    }
}

impl MatchPattern {
    pub fn is_match<P>(&self, text: P) -> bool
    where
        P: AsRef<str>,
    {
        match self {
            MatchPattern::Regex(rx) => rx.is_match(text.as_ref()),
            MatchPattern::Glob { matcher, .. } => matcher.is_match(text.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_pattern_kinds_are_unequal() {
        let glob = MatchPattern::try_from(globset::Glob::new("a").unwrap()).unwrap();
        let regex = MatchPattern::from(regex::Regex::new("a").unwrap());
        assert_ne!(regex, glob);
        assert_ne!(glob, regex);
    }
}
