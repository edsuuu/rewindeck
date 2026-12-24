//! Endereços em que o programa aceita entrar.

use crate::problem::Problem;

/// HTTPS num servidor da NVIDIA. Não há outro jeito de fazer um pedido de rede neste crate.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Address {
    pub host: String,
    pub path: String,
}

impl Address {
    pub fn parse(url: &str) -> Result<Self, Problem> {
        Self::accept(url).ok_or_else(|| Problem::Answer(format!("endereço recusado: {url}")))
    }

    /// Para onde um redirecionamento leva, com as mesmas exigências.
    pub fn follow(&self, location: &str) -> Result<Self, Problem> {
        if location.starts_with('/') && !location.starts_with("//") {
            return Self::parse(&format!("https://{}{location}", self.host));
        }
        Self::parse(location)
    }

    fn accept(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("https://")?;
        let (host, path) = rest.split_at(rest.find('/')?);
        let host = host.to_ascii_lowercase();
        // Recusa também porta, usuário antes de `@` e barra invertida.
        let plain = host.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'));
        let theirs = host.ends_with(".nvidia.com") || host.ends_with(".geforce.com");
        let printable = path.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'\\');
        (plain && theirs && printable).then(|| Self { host, path: path.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_on_nvidia_servers_is_accepted() {
        let address = Address::parse("https://us.download.nvidia.com/Windows/621.47/a.exe").unwrap();
        assert_eq!((address.host.as_str(), address.path.as_str()), ("us.download.nvidia.com", "/Windows/621.47/a.exe"));
        for url in [
            "http://us.download.nvidia.com/a.exe",
            "https://nvidia.com.example.org/a.exe",
            "https://evilnvidia.com/a.exe",
            "https://example.org/.nvidia.com/a.exe",
            "https://example.org\\.nvidia.com/a.exe",
            "https://example.org#.nvidia.com/a.exe",
            "https://user@us.download.nvidia.com/a.exe",
            "https://us.download.nvidia.com:8080/a.exe",
            "https://us.download.nvidia.com/a b.exe",
            "https://us.download.nvidia.com",
            "",
        ] {
            assert!(Address::parse(url).is_err(), "{url}");
        }
    }

    #[test]
    fn a_redirect_cannot_leave_nvidia() {
        let start = Address::parse("https://www.nvidia.com/a").unwrap();
        assert_eq!(start.follow("/b").unwrap().path, "/b");
        assert_eq!(start.follow("https://gfwsl.geforce.com/c").unwrap().host, "gfwsl.geforce.com");
        for location in ["//example.org/x", "https://example.org/x", "http://www.nvidia.com/x", "x"] {
            assert!(start.follow(location).is_err(), "{location}");
        }
    }
}
