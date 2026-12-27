//! Número de versão do Rewindeck.

use std::fmt;

/// `0.9.2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// A deste programa.
    pub fn current() -> Self {
        // O Cargo só aceita versões assim. Se um dia vier outra coisa, qualquer publicada é mais nova.
        Self::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Self([0; 3]))
    }

    /// Só três números: o texto vem da internet e vira nome de arquivo e endereço.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let is_number = (1..=5).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit());
            is_number.then(|| part.parse().ok()).flatten()
        });
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(numbers))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(formatter, "{major}.{minor}.{patch}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_and_not_by_text() {
        assert!(Version::parse("0.10.0") > Version::parse("0.9.12"));
        assert!(Version::parse("1.0.0") > Version::parse("0.99.99"));
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn anything_else_is_not_a_version() {
        for text in ["", "1", "1.2", "1.2.3.4", "v1.2.3", "1.2.3-beta", "1.2.", "+1.2.3", "../1.2", "1.2.123456"] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }
}
