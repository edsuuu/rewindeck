//! Pedidos de rede pelo WinHTTP, que já vem no Windows e usa o proxy e os certificados dele.

use std::{
    ffi::c_void,
    io::{self, Read},
    ptr::null_mut,
};

use windows::{
    Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_CONTENT_RANGE, WINHTTP_QUERY_LOCATION,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::{address::Address, problem::Problem};

/// Milissegundos sem resposta até desistir. O último também limita quanto um cancelamento demora com a rede parada.
const CONNECT_TIMEOUT: i32 = 10_000;
const READ_TIMEOUT: i32 = 20_000;
/// A lista de placas tem 93 KB e a resposta da busca tem 8 KB.
const LONGEST_TEXT: u64 = 8 * 1024 * 1024;
const MOST_REDIRECTS: usize = 5;

/// A rede, para os testes rodarem sem ela.
pub(crate) trait Net: Send + Sync {
    fn text(&self, url: &str) -> Result<String, Problem>;
    /// O arquivo a partir do byte `from`. O servidor pode ignorar isso: vale o `start` da resposta.
    fn open(&self, url: &str, from: u64) -> Result<Reply, Problem>;
}

pub(crate) struct Reply {
    pub start: u64,
    /// Tamanho do arquivo inteiro.
    pub total: u64,
    pub body: Box<dyn Read>,
}

pub(crate) struct Http;

impl Net for Http {
    fn text(&self, url: &str) -> Result<String, Problem> {
        let response = Response::get(url, 0)?;
        response.expect_ok()?;
        let mut bytes = Vec::new();
        response.take(LONGEST_TEXT).read_to_end(&mut bytes).map_err(|error| Problem::Network(error.to_string()))?;
        Ok(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').into())
    }

    fn open(&self, url: &str, from: u64) -> Result<Reply, Problem> {
        let response = Response::get(url, from)?;
        match Plan::read(response.status()?, response.header(WINHTTP_QUERY_CONTENT_RANGE).as_deref(), response.length(), from)? {
            Plan::Body { start, total } => Ok(Reply { start, total, body: Box::new(response) }),
            // O pedaço guardado não serve mais. Com `from` zero o plano nunca é este.
            Plan::Restart => self.open(url, 0),
        }
    }
}

/// O que fazer com a resposta a um pedido de pedaço.
#[derive(Debug, PartialEq)]
enum Plan {
    Body { start: u64, total: u64 },
    Restart,
}

impl Plan {
    fn read(status: u32, range: Option<&str>, length: Option<u64>, from: u64) -> Result<Self, Problem> {
        let strange = || Problem::Answer(format!("resposta {status}, Content-Range {range:?}, Content-Length {length:?}"));
        // `bytes 10-99/100`.
        let (piece, total) = match range.and_then(|range| range.trim().strip_prefix("bytes ")?.split_once('/')) {
            Some((piece, total)) => (Some(piece), total.parse().ok()),
            None => (None, None),
        };
        match status {
            200 => Ok(Self::Body { start: 0, total: length.ok_or_else(strange)? }),
            206 => {
                let start = piece.and_then(|piece| piece.split_once('-')?.0.parse::<u64>().ok());
                if start != Some(from) {
                    return Err(strange());
                }
                Ok(Self::Body { start: from, total: total.ok_or_else(strange)? })
            }
            416 if from > 0 => Ok(Self::Restart),
            408 | 429 | 500.. => Err(Problem::Network(format!("resposta {status}"))),
            _ => Err(strange()),
        }
    }
}

/// Uma conversa com o servidor. Os campos fecham na ordem em que estão: do pedido para a sessão.
struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

impl Response {
    /// Segue os redirecionamentos aqui, e não no WinHTTP, para conferir cada endereço antes de entrar nele.
    fn get(url: &str, from: u64) -> Result<Self, Problem> {
        let mut address = Address::parse(url)?;
        for _ in 0..=MOST_REDIRECTS {
            let response = Self::send(&address, from).map_err(|error| network(&address, &error))?;
            if !matches!(response.status()?, 301 | 302 | 303 | 307 | 308) {
                return Ok(response);
            }
            let location = response.header(WINHTTP_QUERY_LOCATION).ok_or_else(|| Problem::Answer("redirecionamento sem destino".into()))?;
            address = address.follow(&location)?;
        }
        Err(Problem::Answer(format!("redirecionamentos demais a partir de {url}")))
    }

    fn send(address: &Address, from: u64) -> windows::core::Result<Self> {
        let range: Vec<u16> = if from > 0 { format!("Range: bytes={from}-").encode_utf16().collect() } else { Vec::new() };
        // SAFETY: os textos vivem durante as chamadas, e cada alça só é usada depois de conferida e enquanto o seu dono vive.
        unsafe {
            let session =
                Handle::new(WinHttpOpen(w!("Mozilla/5.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
            WinHttpSetTimeouts(session.0, CONNECT_TIMEOUT, CONNECT_TIMEOUT, CONNECT_TIMEOUT, READ_TIMEOUT)?;
            let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
            WinHttpSetOption(Some(session.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never))?;
            let host = HSTRING::from(&address.host);
            let connection = Handle::new(WinHttpConnect(session.0, &host, INTERNET_DEFAULT_HTTPS_PORT, 0))?;
            let path = HSTRING::from(&address.path);
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            WinHttpSendRequest(request.0, (!range.is_empty()).then_some(&range[..]), None, 0, 0, 0)?;
            WinHttpReceiveResponse(request.0, null_mut())?;
            Ok(Self { request, _connection: connection, _session: session })
        }
    }

    fn expect_ok(&self) -> Result<(), Problem> {
        match self.status()? {
            200 => Ok(()),
            status => Err(Problem::Network(format!("resposta {status}"))),
        }
    }

    fn status(&self) -> Result<u32, Problem> {
        let status = self.header(WINHTTP_QUERY_STATUS_CODE).and_then(|status| status.parse().ok());
        status.ok_or_else(|| Problem::Answer("resposta sem código".into()))
    }

    fn length(&self) -> Option<u64> {
        self.header(WINHTTP_QUERY_CONTENT_LENGTH)?.parse().ok()
    }

    /// `None` quando a resposta não traz o cabeçalho, ou traz um maior do que faz sentido aqui.
    fn header(&self, which: u32) -> Option<String> {
        let mut text = [0_u16; 2048];
        let mut bytes = size_of_val(&text) as u32;
        // SAFETY: o texto é nosso e `bytes` diz o tamanho dele. O WinHTTP devolve quantos escreveu, sem contar o zero do fim.
        unsafe { WinHttpQueryHeaders(self.request.0, which, PCWSTR::null(), Some(text.as_mut_ptr().cast()), &mut bytes, null_mut()) }
            .ok()?;
        Some(String::from_utf16_lossy(text.get(..bytes as usize / 2)?))
    }
}

impl Read for Response {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut read = 0;
        let room = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        // SAFETY: o WinHTTP escreve no máximo `room` bytes em `buffer`, e a chamada só volta depois de escrever.
        unsafe { WinHttpReadData(self.request.0, buffer.as_mut_ptr().cast(), room, &mut read) }.map_err(io::Error::other)?;
        Ok(read as usize)
    }
}

struct Handle(*mut c_void);

impl Handle {
    /// Alça nula quer dizer que a chamada anterior falhou.
    fn new(handle: *mut c_void) -> windows::core::Result<Self> {
        if handle.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(Self(handle)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a alça é só nossa e é fechada uma vez, aqui.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn network(address: &Address, error: &windows::core::Error) -> Problem {
    Problem::Network(format!("{}: {} (0x{:08X})", address.host, error.message().trim(), error.code().0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_continues_only_from_where_it_was_asked() {
        let body = |start, total| Plan::Body { start, total };
        assert_eq!(Plan::read(200, None, Some(100), 0).unwrap(), body(0, 100));
        assert_eq!(Plan::read(206, Some("bytes 40-99/100"), Some(60), 40).unwrap(), body(40, 100));
        // O servidor ignorou o pedaço e mandou tudo.
        assert_eq!(Plan::read(200, None, Some(100), 40).unwrap(), body(0, 100));
        assert_eq!(Plan::read(416, Some("bytes */100"), Some(0), 120).unwrap(), Plan::Restart);
        assert_eq!(Plan::read(416, None, None, 100).unwrap(), Plan::Restart);

        for (status, range, length, from) in [
            (206, Some("bytes 0-99/100"), Some(100), 40),
            (206, Some("bytes 40-99/*"), Some(60), 40),
            (206, None, Some(60), 40),
            (200, None, None, 0),
            (404, None, Some(9), 0),
            (416, None, None, 0),
        ] {
            assert!(matches!(Plan::read(status, range, length, from), Err(Problem::Answer(_))), "{status} {range:?}");
        }
        assert!(matches!(Plan::read(503, None, None, 0), Err(Problem::Network(_))));
    }

    #[test]
    fn a_strange_address_is_refused_before_any_connection() {
        assert!(matches!(Http.text("http://www.nvidia.com/"), Err(Problem::Answer(_))));
        assert!(matches!(Http.open("https://example.org/a.exe", 0), Err(Problem::Answer(_))));
    }
}
