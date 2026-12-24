//! Baixar um arquivo grande, em pedaços se a internet cair.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{http::Net, problem::Problem};

/// Quantas vezes seguidas sem baixar nada até desistir.
const FRUITLESS_TRIES: u32 = 3;
/// O maior instalador até hoje tem pouco mais de 1 GB.
const LARGEST: u64 = 8_000_000_000;
const BLOCK: usize = 128 * 1024;

/// Vale para um pedido só: cancelar um não mexe no seguinte.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ticket(Arc<AtomicBool>);

impl Ticket {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_canceled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    fn check(&self) -> Result<(), Problem> {
        if self.is_canceled() { Err(Problem::Canceled) } else { Ok(()) }
    }

    /// Espera, mas não depois de cancelado.
    fn pause(&self, time: Duration) -> Result<(), Problem> {
        let end = Instant::now() + time;
        while let Some(left) = end.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
            self.check()?;
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
        self.check()
    }
}

pub(crate) struct Download<'a> {
    pub net: &'a dyn Net,
    pub url: &'a str,
    pub ticket: &'a Ticket,
    /// Entre uma queda e a tentativa seguinte.
    pub pause: Duration,
}

impl Download<'_> {
    /// Continua do que `file` já tem. `progress` recebe quanto já veio e o tamanho do arquivo inteiro.
    pub fn run(&self, file: &mut File, mut progress: impl FnMut(u64, u64)) -> Result<(), Problem> {
        let mut total = None;
        let mut farthest = file.metadata()?.len();
        let mut fruitless = 0;
        loop {
            self.ticket.check()?;
            match self.attempt(file, &mut total, &mut progress) {
                Err(Problem::Network(why)) => {
                    let reached = file.metadata()?.len();
                    fruitless = if reached > farthest { 0 } else { fruitless + 1 };
                    farthest = farthest.max(reached);
                    tracing::warn!("download do driver parou em {reached} bytes: {why}");
                    if fruitless >= FRUITLESS_TRIES {
                        return Err(Problem::Network(why));
                    }
                    self.ticket.pause(self.pause)?;
                }
                result => return result,
            }
        }
    }

    fn attempt(&self, file: &mut File, total: &mut Option<u64>, progress: &mut impl FnMut(u64, u64)) -> Result<(), Problem> {
        // Pede de novo o último byte que já tem: quando o arquivo está inteiro, o servidor recusa um pedido a partir do fim
        // sem dizer o tamanho, e não daria para saber que não falta nada.
        let mut reply = self.net.open(self.url, file.metadata()?.len().saturating_sub(1))?;
        if reply.total == 0 || reply.total > LARGEST {
            return Err(Problem::Answer(format!("driver com {} bytes", reply.total)));
        }
        // O arquivo mudou no servidor entre um pedaço e outro.
        if *total.get_or_insert(reply.total) != reply.total {
            return Err(Problem::WrongSize);
        }
        file.set_len(reply.start)?;
        file.seek(SeekFrom::Start(reply.start))?;
        let mut received = reply.start;
        progress(received, reply.total);
        let mut block = vec![0; BLOCK];
        loop {
            self.ticket.check()?;
            let count = reply.body.read(&mut block).map_err(|error| Problem::Network(error.to_string()))?;
            if count == 0 {
                break;
            }
            received += count as u64;
            if received > reply.total {
                return Err(Problem::WrongSize);
            }
            file.write_all(&block[..count])?;
            progress(received, reply.total);
        }
        if received < reply.total {
            return Err(Problem::Network(format!("a conexão acabou em {received} de {} bytes", reply.total)));
        }
        if file.metadata()?.len() == reply.total { Ok(()) } else { Err(Problem::WrongSize) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "usa a internet: baixa 3 MB em dois pedaços e para"]
    fn the_real_server_resumes_where_it_stopped() {
        use crate::{catalog::Catalog, fake, http::Http};
        const PIECE: u64 = 1_500_000;
        let offer = Catalog::new(&Http).latest(&fake::computer("1.00")).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.partial");
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        for piece in 1..=2 {
            let (ticket, mut first, mut last) = (Ticket::default(), None, (0, 0));
            let download = Download { net: &Http, url: &offer.url, ticket: &ticket, pause: Duration::ZERO };
            let result = download.run(&mut file, |received, total| {
                first.get_or_insert(received);
                last = (received, total);
                if received >= piece * PIECE {
                    ticket.cancel();
                }
            });
            println!("de {first:?} até {last:?}");
            assert!(matches!(result, Err(Problem::Canceled)));
            assert!(last.1 > 300_000_000 && last.0 < 5_000_000);
            assert_eq!(first == Some(0), piece == 1);
        }
        // O segundo pedaço tem de ser o que o servidor manda quando se pede tudo de uma vez.
        let saved = std::fs::read(&path).unwrap();
        let mut whole = vec![0; saved.len()];
        Http.open(&offer.url, 0).unwrap().body.read_exact(&mut whole).unwrap();
        assert!(saved.starts_with(b"MZ") && saved == whole);

        // Quem já tem tudo baixa só o último byte; quem tem mais do que o arquivo recomeça.
        let total = Http.open(&offer.url, 0).unwrap().total;
        let mut end = Http.open(&offer.url, total - 1).unwrap();
        assert_eq!((end.start, end.total, end.body.read_to_end(&mut Vec::new()).unwrap()), (total - 1, total, 1));
        assert_eq!(Http.open(&offer.url, total).unwrap().start, 0);
    }
}
