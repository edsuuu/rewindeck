//! Pedidos de rede pelo `curl`, que já vem no Windows 10 e 11 e na maioria dos Linux.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::problem::Problem;

/// A resposta da busca tem poucos KB.
const LONGEST_TEXT: u64 = 4 * 1024 * 1024;

/// A rede, para os testes rodarem sem ela.
pub(crate) trait Net: Send + Sync {
    fn text(&self, url: &str) -> Result<String, Problem>;
    /// Guarda em `path` o arquivo, que tem no máximo `bytes`.
    fn save(&self, url: &str, path: &Path, bytes: u64) -> Result<(), Problem>;
}

pub struct Curl {
    program: PathBuf,
    /// As únicas variáveis que ele enxerga. `None`: todas.
    variables: Option<Vec<(String, PathBuf)>>,
}

impl Curl {
    /// O do Windows, na pasta de sistema `system`. O Rewindeck roda como administrador, e variáveis e ajustes do `curl` qualquer
    /// programa da pessoa pode mudar: com eles se desviaria o download. Por isso ele não vê nenhum.
    pub fn windows(system: &Path) -> Self {
        let root = system.parent().unwrap_or(system).to_path_buf();
        Self { program: system.join("curl.exe"), variables: Some(vec![("SystemRoot".into(), root)]) }
    }

    /// O do caminho de programas.
    pub fn from_path() -> Self {
        Self { program: "curl".into(), variables: None }
    }

    /// Só HTTPS, também nos redirecionamentos.
    fn run(&self, url: &str, limit: u64, seconds: u32, output: Option<&Path>) -> Result<Vec<u8>, Problem> {
        let mut command = Command::new(&self.program);
        // Tem de ser o primeiro: é o que faz o `curl` não ler o arquivo de ajustes da pessoa.
        command.arg("-q");
        command.args(["--proto", "=https", "--proto-redir", "=https", "--tlsv1.2", "--location", "--max-redirs", "5"]);
        command.args(["--fail", "--silent", "--show-error", "--connect-timeout", "15", "--user-agent", "Rewindeck"]);
        command.args(["--max-time", &seconds.to_string(), "--max-filesize", &limit.to_string()]);
        if let Some(path) = output {
            command.arg("--output").arg(path);
        }
        command.arg(url).stdin(Stdio::null());
        if let Some(variables) = &self.variables {
            command.env_clear().envs(variables.iter().map(|(name, value)| (name, value)));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let result = command.output().map_err(|error| Problem::Network(format!("curl não abriu: {error}")))?;
        if result.status.success() {
            return Ok(result.stdout);
        }
        Err(Problem::Network(String::from_utf8_lossy(&result.stderr).trim().to_owned()))
    }
}

impl Net for Curl {
    fn text(&self, url: &str) -> Result<String, Problem> {
        let bytes = self.run(url, LONGEST_TEXT, 60, None)?;
        String::from_utf8(bytes).map_err(|error| Problem::Answer(error.to_string()))
    }

    fn save(&self, url: &str, path: &Path, bytes: u64) -> Result<(), Problem> {
        self.run(url, bytes, 15 * 60, Some(path)).map(drop)
    }
}
