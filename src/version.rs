//! Version numbers as images and releases write them.

/// The running binary's version: injected by the release workflow (`DOZY_VERSION`,
/// the tag without its `v`), the Cargo version for local builds.
pub const CURRENT: &str = match option_env!("DOZY_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub v_prefix: bool,
    pub numbers: Vec<u64>,
    /// Whatever follows the numbers: `-alpine`, `-r0-ls74`.
    pub suffix: String,
}

impl Version {
    /// `None` for names like `latest`, `main` or `release`.
    pub fn parse(text: &str) -> Option<Version> {
        let v_prefix = text.starts_with('v');
        let bare = text.strip_prefix('v').unwrap_or(text);
        let end = bare.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(bare.len());
        let (head, suffix) = bare.split_at(end);
        let numbers = head.trim_end_matches('.').split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u64>>>()?;
        Some(Version { v_prefix, numbers, suffix: suffix.to_string() })
    }

    pub fn same_shape(&self, other: &Version) -> bool {
        self.v_prefix == other.v_prefix && self.numbers.len() == other.numbers.len() && self.suffix == other.suffix
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing() {
        assert_eq!(Version::parse("v1.2.3").unwrap().numbers, [1, 2, 3]);
        assert_eq!(Version::parse("18.7-alpine").unwrap().suffix, "-alpine");
        assert_eq!(Version::parse("0.25.242-ls74").unwrap().numbers, [0, 25, 242]);
        assert!(Version::parse("latest").is_none());
        assert!(Version::parse("v").is_none());
    }
}
