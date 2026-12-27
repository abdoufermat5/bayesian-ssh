//! SemVer 2.0.0 parsing, ordering, and release-tag validation.

use std::cmp::Ordering;
use std::fmt;

/// A dot-separated pre-release identifier per SemVer 2.0.0 §9.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreIdent {
    /// All-ASCII-digit identifier; compared numerically and always ordered
    /// before [`PreIdent::AlphaNumeric`].
    Numeric(u64),
    /// Identifier containing at least one non-digit ASCII character; compared
    /// lexically in ASCII sort order.
    AlphaNumeric(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNumeric(a), Self::AlphaNumeric(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for PreIdent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Numeric(n) => write!(f, "{n}"),
            Self::AlphaNumeric(s) => f.write_str(s),
        }
    }
}

/// Parsed semantic version (build metadata ignored for precedence).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<PreIdent>,
}

impl SemVer {
    /// Parse a version string such as `"3.0.0"`, `"v3.0.0-rc.1"`, or
    /// `"V3.0.0-alpha.1+build.42"`.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);

        // Strip optional build metadata (+...).
        let (without_build, _) = match without_v.split_once('+') {
            Some((core, build)) if !build.is_empty() => (core, Some(build)),
            Some(_) => return None,
            None => (without_v, None),
        };

        // Split optional pre-release (-...).
        let (core, pre_raw) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };

        let mut parts = core.split('.');
        let major = parse_numeric_part(parts.next()?)?;
        let minor = parse_numeric_part(parts.next()?)?;
        let patch = parse_numeric_part(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }

        let pre = match pre_raw {
            None => Vec::new(),
            Some(p) => {
                if p.is_empty() {
                    return None;
                }
                let mut idents = Vec::new();
                for ident in p.split('.') {
                    if ident.is_empty()
                        || !ident
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        return None;
                    }
                    if ident.bytes().all(|b| b.is_ascii_digit()) {
                        let num = ident.parse::<u64>().ok()?;
                        idents.push(PreIdent::Numeric(num));
                    } else {
                        idents.push(PreIdent::AlphaNumeric(ident.to_string()));
                    }
                }
                idents
            }
        };

        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            f.write_str("-")?;
            for (idx, ident) in self.pre.iter().enumerate() {
                if idx > 0 {
                    f.write_str(".")?;
                }
                write!(f, "{ident}")?;
            }
        }
        Ok(())
    }
}

/// Validate a GitHub release tag against `^v[0-9][0-9A-Za-z.+-]*$` with no `..`,
/// slashes, or whitespace.
pub fn is_valid_release_tag(tag: &str) -> bool {
    if tag.len() < 2 || tag.len() > 128 || tag.contains("..") {
        return false;
    }
    let bytes = tag.as_bytes();
    if bytes[0] != b'v' || !bytes[1].is_ascii_digit() {
        return false;
    }
    bytes[2..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
}

/// Return `true` when both strings parse as valid [`SemVer`] and `candidate > current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!(
        (SemVer::parse(candidate), SemVer::parse(current)),
        (Some(cand), Some(curr)) if cand > curr
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_core_and_prerelease_and_build() {
        let v = SemVer::parse("v3.0.0-rc.1+sha.abc123").unwrap();
        assert_eq!(v.major, 3);
        assert_eq!(v.minor, 0);
        assert_eq!(v.patch, 0);
        assert_eq!(
            v.pre,
            vec![PreIdent::AlphaNumeric("rc".into()), PreIdent::Numeric(1)]
        );
        assert_eq!(v.to_string(), "3.0.0-rc.1");

        let upper = SemVer::parse("V1.2.3").unwrap();
        assert_eq!(upper.to_string(), "1.2.3");
        assert!(upper.pre.is_empty());
    }

    #[test]
    fn rejects_invalid_versions() {
        for bad in [
            "",
            "v",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.3-",
            "1.2.3-rc..1",
            "1.2.3-rc/1",
            "1.2.3+",
            "+1.2.3",
            "v1.-2.3",
        ] {
            assert!(SemVer::parse(bad).is_none(), "should reject {bad:?}");
        }
    }

    #[test]
    fn orders_prerelease_chain_per_semver() {
        let chain = [
            "3.0.0-alpha",
            "3.0.0-alpha.1",
            "3.0.0-alpha.beta",
            "3.0.0-beta",
            "3.0.0-beta.2",
            "3.0.0-beta.11",
            "3.0.0-rc.1",
            "3.0.0-rc.2",
            "3.0.0",
            "3.0.1",
        ];
        for pair in chain.windows(2) {
            let a = SemVer::parse(pair[0]).unwrap();
            let b = SemVer::parse(pair[1]).unwrap();
            assert!(a < b, "expected {a} < {b}");
            assert!(is_newer(pair[1], pair[0]));
            assert!(!is_newer(pair[0], pair[1]));
        }
        assert!(!is_newer("3.0.0+build.2", "3.0.0+build.1"));
        assert!(SemVer::parse("1.0.0-1").unwrap() < SemVer::parse("1.0.0-alpha").unwrap());
    }

    #[test]
    fn validates_release_tags() {
        for ok in ["v3.0.0", "v3.0.0-rc.1", "v3.0.0-alpha.1+build.7", "v0.1.0"] {
            assert!(is_valid_release_tag(ok), "should accept {ok:?}");
        }
        for bad in [
            "",
            "3.0.0",
            "V3.0.0",
            "v",
            "vnext",
            "v3..0.0",
            "v3.0.0/../main",
            "v3.0.0/extra",
            "v3.0.0 beta",
            "v3.0.0;id",
        ] {
            assert!(!is_valid_release_tag(bad), "should reject {bad:?}");
        }
    }
}
