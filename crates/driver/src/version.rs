//! Número de versão do driver.

use std::fmt;

/// `621.47`. O Windows guarda o mesmo número como `32.0.16.2147`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version {
    major: u32,
    minor: u32,
}

impl Version {
    /// Só aceita `maior.menor`: o texto vem da internet e vira nome de arquivo.
    pub fn parse(text: &str) -> Option<Self> {
        let (major, minor) = text.trim().split_once('.')?;
        let number = |part: &str, most: usize| {
            let is_number = (1..=most).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit());
            is_number.then(|| part.parse().ok()).flatten()
        };
        Some(Self { major: number(major, 4)?, minor: number(minor, 2)? })
    }

    /// Das quatro partes de 16 bits que o Windows informa, valem os cinco últimos algarismos.
    pub fn from_windows(packed: i64) -> Self {
        let part = |shift: u32| (packed >> shift) as u32 & 0xFFFF;
        let digits = (part(16) * 10_000 + part(0)) % 100_000;
        Self { major: digits / 100, minor: digits % 100 }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{:02}", self.major, self.minor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_compare_by_number_and_not_by_text() {
        assert!(version("621.47") > version("621.5"));
        assert!(version("1000.01") > version("999.99"));
        assert!(version("621.47") > version("620.99"));
        assert_eq!(version("621.05"), version("621.5"));
        assert_eq!(version("621.05").to_string(), "621.05");
    }

    #[test]
    fn the_windows_number_becomes_the_nvidia_one() {
        let packed = |parts: [i64; 4]| parts.iter().fold(0, |all, part| all << 16 | part);
        assert_eq!(Version::from_windows(packed([32, 0, 16, 2147])).to_string(), "621.47");
        assert_eq!(Version::from_windows(packed([32, 0, 15, 6094])).to_string(), "560.94");
        assert_eq!(Version::from_windows(packed([31, 0, 15, 1])).to_string(), "500.01");
    }

    #[test]
    fn anything_else_is_not_a_version() {
        for text in ["", "621", "621.", ".47", "621.471", "621.4a", "-1.10", "../../x.1", "1.2.3", "+1.2"] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }
}
