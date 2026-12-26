//! Os métodos de captura e a troca entre eles: o NvFBC primeiro, e os dois do Windows de reserva. Para o resto do motor é uma fonte de vídeo como outra qualquer.

use std::{mem, sync::Arc};

use rewindeck_core::{
    black::{self, Comparison, Decider, Grid, Limits, Verdict},
    contract::{CaptureConfig, CaptureStatus, Error, Method, MethodChoice, Notice, NvFbcState, Probe, SECOND, Tick},
};

use crate::sources::{Frame, Image, VideoSource};

/// Entre as comparações que vêm antes do primeiro quadro.
const FIRST_PROBES: Tick = SECOND / 10;
/// Quanto o começo do vídeo pode esperar por elas.
const START_LIMIT: Tick = SECOND / 2;
/// Sem pedido de quadro por este tempo, a captura estava parada.
const STOPPED: Tick = 2 * SECOND;
const RETRY_EVERY: Tick = SECOND / 4;
/// Na reserva, de quanto em quanto tempo o NvFBC é tentado de novo, e até onde isso cresce se ele continuar falhando.
const RETURN_EVERY: Tick = SECOND;
const LONGEST_RETURN: Tick = 60 * SECOND;
/// O NvFBC que cai antes disto depois de voltar ainda não está bom.
const STEADY: Tick = 10 * SECOND;
/// Quantas falhas, ou mudanças da tela que não chegaram, tiram um método de uso.
const LIMIT_OF_FAILURES: u32 = 3;

/// Um jeito de capturar um monitor. Erro em qualquer chamada fecha a captura, e a tentativa seguinte abre outra.
pub trait CaptureMethod: Send {
    /// Recebe o que chegou até `until`. Verdadeiro quando a imagem mudou desde a chamada anterior.
    fn poll(&mut self, until: Tick) -> Result<bool, Error>;
    /// A última imagem recebida. `None`: ainda não chegou nenhuma.
    fn frame(&mut self) -> Result<Option<Frame>, Error>;
    /// A mesma imagem, reduzida para `black::PROBE_SIZE`.
    fn probe(&mut self) -> Result<Option<Probe>, Error>;
    /// Chamado a cada quadro no método parado, para quem tem fila não guardar imagem velha.
    fn idle(&mut self, _until: Tick) -> Result<(), Error> {
        Ok(())
    }
}

pub type Open = Box<dyn FnMut() -> Result<Box<dyn CaptureMethod>, Error> + Send>;

pub struct Setup {
    /// Nome que o Windows dá à saída, como `DISPLAY1`.
    pub monitor: String,
    /// Tamanho do vídeo. Não muda, mesmo que o monitor mude.
    pub size: (u32, u32),
    pub config: CaptureConfig,
    pub limits: Limits,
    pub wgc: Open,
    pub dda: Open,
    /// Captura NVIDIA, a primeira no automático. `None`: o monitor não está numa placa NVIDIA.
    pub nvfbc: Option<Open>,
    /// O que impede o NvFBC agora. Enquanto não for `Ready`, nem adianta tentar.
    pub nvfbc_state: Box<dyn FnMut() -> NvFbcState + Send>,
    /// Títulos das janelas que pedem para não ser capturadas.
    pub protected_windows: Box<dyn FnMut() -> Vec<String> + Send>,
}

/// Quando tentar o NvFBC de novo.
struct Return {
    ask: Box<dyn FnMut() -> NvFbcState + Send>,
    at: Tick,
    every: Tick,
    /// Desde quando ele está aberto na tentativa de agora, sem ter entregado imagem.
    trying: Option<Tick>,
    /// Quando voltou pela última vez.
    since: Option<Tick>,
}

impl Return {
    fn fell(&mut self, now: Tick) {
        let unsteady = self.since.take().is_some_and(|since| now - since < STEADY);
        self.every = if unsteady { (self.every * 2).min(LONGEST_RETURN) } else { RETURN_EVERY };
        self.trying = None;
        self.at = now + self.every;
    }

    fn failed(&mut self, now: Tick) {
        self.every = (self.every * 2).min(LONGEST_RETURN);
        self.trying = None;
        self.at = now + self.every;
    }
}

pub struct Switcher {
    monitor: String,
    size: (u32, u32),
    choice: MethodChoice,
    limits: Limits,
    slots: [Slot; 3],
    active: Method,
    /// O automático começa pelo NvFBC.
    prefers_nvfbc: bool,
    /// Método do Windows que entra quando o NvFBC falha.
    backup: Method,
    comeback: Return,
    nvfbc_state: NvFbcState,
    protected_windows: Box<dyn FnMut() -> Vec<String> + Send>,
    decider: Decider,
    /// Instante do último pedido.
    last: Option<Tick>,
    /// Desde quando compara os métodos antes do primeiro quadro.
    starting: Option<Tick>,
    next_probe: Tick,
    /// Deve uma imagem a quem grava: por ser o começo, por ter trocado de método ou porque a tela mudou.
    pending: bool,
    /// Desde quando deve, sem ter o que entregar.
    waiting: Option<Tick>,
    /// Última imagem que o método em uso recebeu desde a sonda anterior.
    moved: Option<Tick>,
    /// Mudanças da tela que o outro método viu e o método em uso não entregou.
    missed: u32,
    /// Grade do outro método na última sonda.
    seen: Option<Grid>,
    verdict: Verdict,
    probes: Option<Arc<[Probe; 2]>>,
    /// As janelas protegidas já avisadas nesta gravação. Cada uma se diz uma vez.
    windows: Vec<String>,
    notices: Vec<Notice>,
}

impl Switcher {
    pub fn new(setup: Setup) -> Self {
        let Setup { monitor, size, config, limits, wgc, dda, nvfbc, nvfbc_state, protected_windows } = setup;
        let prefers_nvfbc = nvfbc.is_some();
        let backup = config.last_good.get(&monitor).copied().filter(|method| *method != Method::NvFbc).unwrap_or(Method::Wgc);
        let active = match config.choice {
            MethodChoice::Fixed(method) => method,
            MethodChoice::Auto if prefers_nvfbc => Method::NvFbc,
            MethodChoice::Auto => backup,
        };
        Self {
            monitor,
            size,
            choice: config.choice,
            limits,
            slots: [
                Slot::new(wgc),
                Slot::new(dda),
                Slot::new(nvfbc.unwrap_or_else(|| Box::new(|| Err(Error::Capture("NvFBC indisponível nesta fonte".into()))))),
            ],
            active,
            prefers_nvfbc,
            backup,
            comeback: Return { ask: nvfbc_state, at: 0, every: RETURN_EVERY, trying: None, since: None },
            nvfbc_state: if prefers_nvfbc { NvFbcState::Ready } else { NvFbcState::Unavailable },
            protected_windows,
            decider: Decider::new(limits),
            last: None,
            starting: None,
            next_probe: 0,
            pending: false,
            waiting: None,
            moved: None,
            missed: 0,
            seen: None,
            verdict: Verdict::NotChecked,
            probes: None,
            windows: Vec::new(),
            notices: Vec::new(),
        }
    }

    fn slot(&mut self, method: Method) -> &mut Slot {
        &mut self.slots[method as usize]
    }

    fn other(&self) -> Method {
        match self.active {
            Method::Wgc => Method::Dda,
            Method::Dda => Method::Wgc,
            Method::NvFbc => Method::Wgc,
        }
    }

    /// Pergunta ao driver e à tela o que impede o NvFBC, e devolve a resposta. O estado guardado conta também a recusa ao
    /// abrir: há driver que não sabe responder, e só uma nova tentativa diz se ela acabou.
    fn look_at_nvfbc(&mut self) -> NvFbcState {
        if !self.prefers_nvfbc {
            return NvFbcState::Unavailable;
        }
        let answer = (self.comeback.ask)();
        let refused = self.slot(Method::NvFbc).refused;
        self.nvfbc_state = if answer == NvFbcState::Ready && refused { NvFbcState::Off } else { answer };
        answer
    }

    fn is_automatic(&self) -> bool {
        self.choice == MethodChoice::Auto
    }

    /// Começa do zero: o que estiver aberto desde a última gravação guarda imagem velha.
    fn start(&mut self, now: Tick) {
        self.slots.iter_mut().for_each(Slot::close);
        if self.is_automatic() && self.prefers_nvfbc && self.active != Method::NvFbc {
            // A gravação anterior terminou na reserva. Esta tenta o NvFBC de novo.
            self.backup = mem::replace(&mut self.active, Method::NvFbc);
            self.probes = None;
        }
        self.decider = Decider::new(self.limits);
        self.verdict = Verdict::NotChecked;
        self.windows.clear();
        self.look_at_nvfbc();
        (self.comeback.every, self.comeback.trying, self.comeback.since) = (RETURN_EVERY, None, None);
        self.starting = (self.is_automatic() && self.limits.probe_every > 0).then_some(now);
        self.next_probe = if self.starting.is_some() { now } else { now + self.limits.probe_every };
        self.resend();
        self.forget();
    }

    fn forget(&mut self) {
        self.moved = None;
        self.missed = 0;
        self.seen = None;
    }

    /// Compara os dois métodos antes do primeiro quadro. Verdadeiro quando já dá para começar, com o método em uso.
    fn compare_first(&mut self, now: Tick, since: Tick) -> Result<bool, Error> {
        let (active, other) = (self.active, self.other());
        let works = self.slot(active).poll(now);
        let backup_works = self.slot(other).poll(now).is_ok();
        if now >= self.next_probe {
            let comparison = self.compare(now);
            if self.decider.observe(now, &comparison) {
                self.switch(other);
                return Ok(true);
            }
            if self.probes.is_some() && !self.decider.is_suspicious() {
                self.next_probe = now + self.limits.probe_every;
                return Ok(true);
            }
            self.next_probe = now + if self.probes.is_some() { FIRST_PROBES } else { 0 };
        }
        let late = now - since >= START_LIMIT;
        if self.slot(active).has_image && (late || !backup_works) {
            return Ok(true);
        }
        if self.slot(other).has_image && (late || works.is_err()) {
            self.switch(other);
            return Ok(true);
        }
        if backup_works { Ok(false) } else { works.map(|_| false) }
    }

    /// Reduz as duas imagens do mesmo instante e guarda o que elas mostram.
    fn compare(&mut self, now: Tick) -> Comparison {
        let (active, other) = (self.active, self.other());
        // Erro aqui não é aviso: sem o outro método não há o que comparar, e a próxima sonda tenta de novo.
        let _ = self.slot(other).poll(now);
        let [wgc_slot, dda_slot, _] = self.slots.each_mut();
        let [wgc, dda] = [wgc_slot, dda_slot].map(|slot| slot.image(now, |capture| capture.probe()).ok().flatten());
        self.probes = wgc.zip(dda).map(|(wgc, dda)| Arc::new([wgc, dda]));
        let comparison = self.probes.as_ref().map(|probes| black::compare(&probes[active as usize], &probes[other as usize], &self.limits));
        let comparison = comparison.unwrap_or_default();

        self.verdict = comparison.verdict;
        // Só o sinal do Windows, sem janela nenhuma pedindo proteção, não vira aviso: ele aparece com a tela inteira visível.
        for title in (self.protected_windows)() {
            if !self.windows.contains(&title) {
                self.notices.push(Notice::ProtectedContent { window: title.clone() });
                self.windows.push(title);
            }
        }
        comparison
    }

    fn check(&mut self, now: Tick) -> Result<(), Error> {
        let comparison = self.compare(now);
        let has_hole = self.decider.observe(now, &comparison);
        let in_doubt = self.missed_a_change(now);
        let is_quiet = self.missed >= LIMIT_OF_FAILURES;
        let switches = self.is_automatic() && (has_hole || is_quiet && self.decider.may_switch(now));
        if switches {
            self.switch(self.other());
            self.decider.switched(now);
        }
        self.next_probe = now + if in_doubt { RETRY_EVERY.min(self.limits.probe_every) } else { self.decider.interval() };
        if is_quiet && !switches {
            self.forget();
            let active = self.active;
            return Err(self.slot(active).go_quiet(now));
        }
        Ok(())
    }

    /// Captura que se cala parece tela parada. O outro método tira a dúvida: se ele viu a tela mudar desde a última
    /// sonda, faltou imagem aqui. Uma falta só não basta, porque um método pode enxergar a mudança depois do outro.
    /// Verdadeiro quando vale sondar de novo logo.
    fn missed_a_change(&mut self, now: Tick) -> bool {
        let other = self.other();
        let grid = self.probes.as_ref().map(|probes| Grid::new(&probes[other as usize].bgra));
        let before = mem::replace(&mut self.seen, grid);
        if let Some(moved) = self.moved.take() {
            self.missed = 0;
            return now - moved >= RETRY_EVERY;
        }
        let missed = before.zip(self.seen.as_ref()).is_some_and(|(before, grid)| black::changed(&before, grid, &self.limits));
        self.missed += u32::from(missed);
        missed
    }

    fn switch(&mut self, to: Method) {
        let from = mem::replace(&mut self.active, to);
        self.notices.push(Notice::MethodSwitched { monitor: self.monitor.clone(), from, to });
        self.pending = true;
        self.forget();
    }

    /// Depois de falhas seguidas, fica com o outro método, se ele tiver imagem agora.
    fn rescue(&mut self, now: Tick) -> Option<Frame> {
        let (active, other) = (self.active, self.other());
        if !self.is_automatic() || self.slot(active).failures < LIMIT_OF_FAILURES {
            return None;
        }
        self.slot(other).poll(now).ok()?;
        let frame = self.slot(other).image(now, |capture| capture.frame()).ok()??;
        let frame = fit(frame, self.size).ok()?;
        self.switch(other);
        self.decider.switched(now);
        self.pending = false;
        Some(frame)
    }

    /// O NvFBC não participa da comparação: ou entrega a imagem, ou falha.
    fn nvfbc(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        if self.slot(Method::NvFbc).poll(until)? {
            self.pending = true;
        }
        if !self.pending {
            return Ok(None);
        }
        let frame = self.slot(Method::NvFbc).image(until, |capture| capture.frame())?;
        self.pending = frame.is_none();
        frame.map(|frame| fit(frame, self.size)).transpose()
    }

    /// No automático, falhas seguidas ou silêncio no começo passam a vez para os métodos do Windows.
    fn gives_up_nvfbc(&mut self, until: Tick, failed: bool) -> bool {
        let silent = self.pending && self.waiting.is_some_and(|since| until - since >= START_LIMIT);
        self.is_automatic() && (silent || failed && self.slot(Method::NvFbc).failures >= LIMIT_OF_FAILURES)
    }

    /// Troca o NvFBC pela reserva e compara os dois métodos do Windows como no começo de uma gravação.
    fn fall_back(&mut self, now: Tick) {
        self.slot(Method::NvFbc).close();
        self.look_at_nvfbc();
        if self.nvfbc_state == NvFbcState::Off {
            self.notices.push(Notice::NvFbcOff);
        }
        self.switch(self.backup);
        self.comeback.fell(now);
        self.waiting = None;
        self.decider = Decider::new(self.limits);
        self.starting = (self.limits.probe_every > 0).then_some(now);
        self.next_probe = now;
    }

    /// A reserva é só para não parar o vídeo: o NvFBC retoma assim que voltar a entregar imagem.
    fn come_back(&mut self, now: Tick) -> Option<Frame> {
        if !self.is_automatic() || !self.prefers_nvfbc || now < self.comeback.at {
            return None;
        }
        if self.comeback.trying.is_none() {
            if self.look_at_nvfbc() != NvFbcState::Ready {
                self.comeback.at = now + RETURN_EVERY;
                return None;
            }
            self.slot(Method::NvFbc).close();
        }
        let since = *self.comeback.trying.get_or_insert(now);
        let size = self.size;
        let slot = self.slot(Method::NvFbc);
        let image = slot.poll(now).and_then(|_| slot.image(now, |capture| capture.frame()));
        match image.and_then(|frame| frame.map(|frame| fit(frame, size)).transpose()) {
            Ok(Some(frame)) => {
                self.switch(Method::NvFbc);
                self.slot(Method::Wgc).close();
                self.slot(Method::Dda).close();
                (self.comeback.trying, self.comeback.since) = (None, Some(now));
                (self.starting, self.waiting, self.pending) = (None, None, false);
                (self.probes, self.verdict) = (None, Verdict::NotChecked);
                Some(frame)
            }
            Ok(None) if now - since < START_LIMIT => None,
            _ => {
                self.slot(Method::NvFbc).close();
                self.comeback.failed(now);
                None
            }
        }
    }

    fn next(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        if self.last.replace(until).is_none_or(|last| until - last > STOPPED) {
            self.start(until);
        }
        if self.active == Method::NvFbc {
            let result = self.nvfbc(until);
            if !self.gives_up_nvfbc(until, result.is_err()) {
                // Falha curta não vira aviso: ou ele volta, ou a reserva entra e avisa.
                return if self.is_automatic() { Ok(result.unwrap_or_default()) } else { result };
            }
            self.fall_back(until);
        } else if let Some(frame) = self.come_back(until) {
            return Ok(Some(frame));
        }
        // Daqui em diante o método em uso é um dos dois do Windows, e `probes` só tem lugar para eles.
        if let Some(since) = self.starting {
            if !self.compare_first(until, since)? {
                return Ok(None);
            }
            self.starting = None;
        } else {
            let (active, other) = (self.active, self.other());
            match self.slot(active).poll(until) {
                Ok(true) => {
                    self.pending = true;
                    self.moved = Some(until);
                }
                Ok(false) => {}
                Err(error) => return self.rescue(until).map(Some).ok_or(error),
            }
            self.slot(other).idle(until);
            if self.limits.probe_every > 0 && until >= self.next_probe {
                self.check(until)?;
            }
        }
        if !self.pending {
            return Ok(None);
        }
        let active = self.active;
        let frame = match self.slot(active).image(until, |capture| capture.frame()) {
            Ok(frame) => frame,
            Err(error) => return self.rescue(until).map(Some).ok_or(error),
        };
        self.pending = frame.is_none();
        frame.map(|frame| fit(frame, self.size)).transpose()
    }
}

impl VideoSource for Switcher {
    fn latest(&mut self, until: Tick) -> Result<Option<Frame>, Error> {
        let frame = self.next(until)?;
        if !self.pending {
            self.waiting = None;
        } else if until - *self.waiting.get_or_insert(until) >= START_LIMIT {
            // Sem imagem o vídeo não começa, ou congela na do método anterior, e isso não pode passar calado.
            return Err(Error::Capture("nenhuma imagem chegou ainda".into()));
        }
        Ok(frame)
    }

    fn resend(&mut self) {
        self.pending = true;
        self.waiting = None;
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn select(&mut self, choice: MethodChoice) {
        let wants_nvfbc = choice == MethodChoice::Fixed(Method::NvFbc) || choice == MethodChoice::Auto && self.prefers_nvfbc;
        if self.active == Method::NvFbc && !wants_nvfbc {
            self.slot(Method::NvFbc).close();
        }
        if wants_nvfbc && self.active != Method::NvFbc {
            self.slot(Method::Wgc).close();
            self.slot(Method::Dda).close();
        }
        if self.active != Method::NvFbc {
            self.backup = self.active;
        }
        self.choice = choice;
        self.decider = Decider::new(self.limits);
        self.next_probe = self.last.unwrap_or_default();
        if wants_nvfbc {
            self.starting = None;
            if self.active != Method::NvFbc {
                self.switch(Method::NvFbc);
            }
            self.probes = None;
            self.verdict = Verdict::NotChecked;
            return;
        }
        match choice {
            // O método pedido antes pode nunca ter entregado nada: compara os dois como no começo.
            MethodChoice::Auto => {
                if self.active == Method::NvFbc {
                    self.switch(self.backup);
                }
                self.starting = self.last.filter(|_| self.pending);
            }
            MethodChoice::Fixed(method) => {
                self.starting = None;
                if method != self.active {
                    self.switch(method);
                }
            }
        }
    }

    fn take_notices(&mut self) -> Vec<Notice> {
        mem::take(&mut self.notices)
    }

    fn status(&self) -> CaptureStatus {
        let nvfbc = if self.active == Method::NvFbc { NvFbcState::Ready } else { self.nvfbc_state };
        CaptureStatus { method: Some(self.active), nvfbc, choice: self.choice, verdict: self.verdict, probes: self.probes.clone() }
    }
}

/// Um método, aberto só quando alguém precisa dele.
struct Slot {
    open: Open,
    capture: Option<Box<dyn CaptureMethod>>,
    has_image: bool,
    /// Seguidas, sem nenhuma imagem entregue no meio.
    failures: u32,
    retry_at: Tick,
    reason: String,
    /// O driver respondeu que o NvFBC está desligado, e nenhuma imagem chegou depois disso.
    refused: bool,
}

impl Slot {
    fn new(open: Open) -> Self {
        Self { open, capture: None, has_image: false, failures: 0, retry_at: Tick::MIN, reason: String::new(), refused: false }
    }

    fn close(&mut self) {
        self.capture = None;
        self.has_image = false;
        self.failures = 0;
        self.retry_at = Tick::MIN;
    }

    /// A primeira falha abre a captura de novo na hora: é o que basta quando a resolução muda.
    fn poll(&mut self, now: Tick) -> Result<bool, Error> {
        let result = self.call(now, |capture| capture.poll(now)).or_else(|_| self.call(now, |capture| capture.poll(now)));
        let changed = result?;
        self.has_image |= changed;
        if self.has_image || self.failures == 0 {
            return Ok(changed);
        }
        // Abriu de novo e continua sem imagem: a falha não acabou.
        if now >= self.retry_at + RETRY_EVERY {
            return Err(self.go_quiet(now));
        }
        if self.failures > 1 { Err(self.error()) } else { Ok(false) }
    }

    /// Só imagem entregue prova que o método voltou.
    fn image<T>(&mut self, now: Tick, act: impl FnOnce(&mut dyn CaptureMethod) -> Result<Option<T>, Error>) -> Result<Option<T>, Error> {
        let image = self.call(now, act)?;
        if image.is_some() {
            self.failures = 0;
            self.refused = false;
        }
        Ok(image)
    }

    fn idle(&mut self, now: Tick) {
        if self.capture.is_some() {
            // O erro já fechou a captura. A próxima sonda abre outra.
            let _ = self.call(now, |capture| capture.idle(now));
        }
    }

    fn call<T>(&mut self, now: Tick, act: impl FnOnce(&mut dyn CaptureMethod) -> Result<T, Error>) -> Result<T, Error> {
        if now < self.retry_at {
            return Err(self.error());
        }
        let result = match &mut self.capture {
            Some(capture) => act(capture.as_mut()),
            closed => (self.open)().and_then(|opened| act(closed.insert(opened).as_mut())),
        };
        if let Err(error) = &result {
            tracing::warn!("{error}");
            self.fail(now, error);
        }
        result
    }

    fn fail(&mut self, now: Tick, error: &Error) {
        self.capture = None;
        self.has_image = false;
        self.refused = matches!(error, Error::NvFbcOff);
        self.failures += 1;
        self.retry_at = if self.failures == 1 { now } else { now + RETRY_EVERY };
        self.reason = match error {
            Error::Capture(reason) => reason.clone(),
            other => other.to_string(),
        };
    }

    /// Não deu erro, mas também não entrega imagem. Vale como falha que já se repetiu, para não passar calada.
    fn go_quiet(&mut self, now: Tick) -> Error {
        self.fail(now, &Error::Capture("a captura parou de entregar imagem".into()));
        self.failures = self.failures.max(2);
        self.error()
    }

    fn error(&self) -> Error {
        Error::Capture(self.reason.clone())
    }
}

/// Onde uma imagem de tamanho `from` cabe inteira em `to`, sem esticar: esquerda, topo, largura e altura, sempre pares.
pub fn inner_area((from_width, from_height): (u32, u32), (width, height): (u32, u32)) -> [u32; 4] {
    let scale = |side: u32, by: u32, over: u32| (u64::from(side) * u64::from(by) / u64::from(over.max(1))) as u32;
    let inner_width = width.min(scale(height, from_width, from_height)) & !1;
    let inner_height = height.min(scale(width, from_height, from_width)) & !1;
    [((width - inner_width) / 2) & !1, ((height - inner_height) / 2) & !1, inner_width, inner_height]
}

/// Encaixa a imagem no tamanho do vídeo. O que sobra fica preto.
// ponytail: vizinho mais próximo, no processador. Só roda quando a placa não entrega no tamanho certo.
fn fit(frame: Frame, to: (u32, u32)) -> Result<Frame, Error> {
    let from = (frame.width, frame.height);
    if from == to {
        return Ok(frame);
    }
    let source = frame.nv12()?;
    if source.is_empty() {
        return Err(Error::Capture("a captura entregou uma imagem vazia".into()));
    }
    let [left, top, inner_width, inner_height] = inner_area(from, to).map(|side| side as usize);
    let (from_width, from_height) = (from.0 as usize, from.1 as usize);
    let (width, height) = (to.0 as usize, to.1 as usize);
    let (luma, chroma) = source.split_at(from_width * from_height);
    let mut image = vec![16; width * height];
    image.resize(width * height * 3 / 2, 128);
    for y in 0..inner_height {
        let line = &luma[y * from_height / inner_height * from_width..][..from_width];
        for x in 0..inner_width {
            image[(top + y) * width + left + x] = line[x * from_width / inner_width];
        }
    }
    for y in 0..inner_height / 2 {
        let line = &chroma[y * from_height / inner_height * from_width..][..from_width];
        for x in 0..inner_width / 2 {
            let (target, origin) = ((height + top / 2 + y) * width + left + x * 2, x * from_width / inner_width * 2);
            image[target..target + 2].copy_from_slice(&line[origin..origin + 2]);
        }
    }
    Ok(Frame { width: to.0, height: to.1, at: frame.at, image: Image::Nv12(image.into()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_fits_without_stretching() {
        assert_eq!(inner_area((1920, 1080), (1920, 1080)), [0, 0, 1920, 1080]);
        assert_eq!(inner_area((1280, 720), (1920, 1080)), [0, 0, 1920, 1080]);
        assert_eq!(inner_area((1024, 768), (1920, 1080)), [240, 0, 1440, 1080]);
        assert_eq!(inner_area((2560, 1080), (1920, 1080)), [0, 134, 1920, 810]);
        assert_eq!(inner_area((1080, 1920), (1920, 1080)), [656, 0, 606, 1080]);
        assert_eq!(inner_area((0, 0), (64, 48)), [32, 24, 0, 0]);
    }
}
