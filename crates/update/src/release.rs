//! A última versão publicada no GitHub.

use serde_json::Value;

use crate::{problem::Problem, version::Version};

pub(crate) const LATEST: &str = "https://api.github.com/repos/edsuuu/rewindeck/releases/latest";
const RELEASES: &str = "https://github.com/edsuuu/rewindeck/releases";
/// O instalador tem 6 MB.
const LARGEST: u64 = 300_000_000;

/// O que serve a este sistema, publicado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    pub version: Version,
    pub bytes: u64,
    /// Em hexadecimal minúsculo.
    pub sha256: String,
}

/// A página de uma versão, para abrir no navegador.
pub fn page(version: Version) -> String {
    format!("{RELEASES}/tag/v{version}")
}

pub(crate) fn file_name(version: Version) -> String {
    if cfg!(windows) { format!("Rewindeck-setup-{version}.exe") } else { format!("Rewindeck-{version}-x86_64.AppImage") }
}

impl Offer {
    /// `None`: a versão publicada não tem arquivo para este sistema.
    pub fn read(answer: &str) -> Result<Option<Self>, Problem> {
        let strange = |what: &str| Problem::Answer(what.to_owned());
        let answer: Value = serde_json::from_str(answer).map_err(|error| Problem::Answer(error.to_string()))?;
        let tag = answer["tag_name"].as_str().ok_or_else(|| strange("sem versão"))?;
        let version = tag.strip_prefix('v').and_then(Version::parse).ok_or_else(|| strange(tag))?;
        let files = answer["assets"].as_array().ok_or_else(|| strange("sem arquivos"))?;
        let name = file_name(version);
        let Some(file) = files.iter().find(|file| file["name"] == name.as_str()) else { return Ok(None) };
        let bytes = file["size"].as_u64().filter(|bytes| (1..=LARGEST).contains(bytes)).ok_or_else(|| strange("tamanho"))?;
        let sha256 = file["digest"].as_str().and_then(|digest| digest.strip_prefix("sha256:"));
        let sha256 = sha256.filter(|text| text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()));
        Ok(Some(Self { version, bytes, sha256: sha256.ok_or_else(|| strange("sem SHA-256"))?.to_ascii_lowercase() }))
    }

    /// Montado aqui, e não lido da resposta: só sai do lugar certo.
    pub fn url(&self) -> String {
        format!("{RELEASES}/download/v{}/{}", self.version, file_name(self.version))
    }
}
