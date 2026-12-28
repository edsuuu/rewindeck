//! O laço do gravador: tique, quadro, som, codificar e mandar para o disco.

use std::{env, mem, path::PathBuf, sync::Arc};

use rewindeck_core::{
    audio::{Mixer, PcmBlock},
    contract::{AudioConfig, Config, Error, Event, FrameCount, Notice, Packet, Request, RestartReason, SECOND, Snapshot, Tick, Track},
    pacing, size,
};

use crate::{
    disk::{Disk, Job, Outcome, Storage, context},
    recording::Start,
    replay::Opening,
    sources::{AudioEncoder, AudioSource, Clock, Encoder, Frame, VideoSource},
    take::Take,
    trim::trim,
    voice::Voice,
};

/// Quanto o som pode demorar para chegar do dispositivo antes de contar como silêncio.
const SOUND_LATENESS: Tick = SECOND / 10;
/// Os quadros perdidos viram um aviso a cada tanto, e não um por quadro.
const DROPPED_WINDOW: Tick = 5 * SECOND;
/// Buraco entre dois tiques que só a suspensão do computador explica.
const CLOCK_JUMP: Tick = 2 * SECOND;
/// Quanto o codificador pode receber quadros sem devolver nada.
const MUTE_LIMIT: Tick = 5 * SECOND;

pub struct Parts {
    pub source: Box<dyn VideoSource>,
    pub encoder: Box<dyn Encoder>,
    pub clock: Arc<dyn Clock>,
    pub config: Config,
    /// Dá o caminho do próximo vídeo. A gravação exige um que não exista; o replay salvo e o corte numeram.
    pub new_path: Box<dyn FnMut() -> PathBuf + Send>,
}

pub type NewAudioEncoder = Box<dyn FnMut(Track) -> Result<Box<dyn AudioEncoder>, Error> + Send>;

pub struct Sound {
    pub system: Box<dyn AudioSource>,
    pub microphone: Option<Box<dyn AudioSource>>,
    /// Chamada uma vez por trilha, no começo de cada gravação e do replay.
    pub new_encoder: NewAudioEncoder,
}

pub type NewEncoder = Box<dyn FnMut() -> Result<Box<dyn Encoder>, Error> + Send>;

pub struct Engine {
    source: Box<dyn VideoSource>,
    encoder: Box<dyn Encoder>,
    new_encoder: Option<NewEncoder>,
    clock: Arc<dyn Clock>,
    config: Config,
    new_path: Box<dyn FnMut() -> PathBuf + Send>,
    sound: Option<Sound>,
    voice: Voice,
    disk: Disk,
    frame: Option<Frame>,
    last: Option<u64>,
    /// Último índice codificado. Difere de `last` quando o disco lento faz pular.
    encoded: Option<u64>,
    /// Desde quando o codificador recebe quadros sem devolver nada.
    mute_since: Option<Tick>,
    /// Este codificador já entregou algum pacote. Um que nunca entregou não é trocado por outro igual.
    delivered: bool,
    /// Tempo que o motor passou esperando o disco desde o último tique.
    blocked: Tick,
    frames: FrameCount,
    recording: Option<Recording>,
    replay: Option<Replaying>,
    capture_failed: bool,
    /// Quadros pulados por causa do disco que ainda não viraram aviso, e quando o primeiro deles foi.
    dropped: Option<(u64, Tick)>,
    notices: Vec<Notice>,
}

struct Recording {
    path: PathBuf,
    take: Take,
    /// O arquivo só pode ser criado com o primeiro pacote de vídeo: antes dele o codificador pode não saber os próprios parâmetros.
    opened: bool,
    /// Som que chegou antes disso.
    early: Vec<Packet>,
}

#[derive(Default)]
struct Replaying {
    take: Take,
    window: Tick,
    /// Fim do que já foi salvo: o contador recomeça daí.
    saved: Tick,
    /// A pessoa já sabe que está ligado. Um reinício não avisa de novo.
    announced: bool,
}

impl Engine {
    pub fn new(parts: Parts) -> Self {
        let Parts { source, encoder, clock, config, new_path } = parts;
        Self {
            source,
            encoder,
            new_encoder: None,
            clock,
            config,
            new_path,
            sound: None,
            voice: Voice::default(),
            disk: Disk::new(Storage::default()),
            frame: None,
            last: None,
            encoded: None,
            mute_since: None,
            delivered: false,
            blocked: 0,
            frames: FrameCount::default(),
            recording: None,
            replay: None,
            capture_failed: false,
            dropped: None,
            notices: Vec::new(),
        }
    }

    /// Sem isto a gravação sai sem som.
    pub fn with_sound(mut self, sound: Sound) -> Self {
        self.config.audio.microphone = sound.microphone.is_some();
        self.sound = Some(sound);
        self
    }

    pub fn with_storage(mut self, storage: Storage) -> Self {
        self.disk = Disk::new(storage);
        self
    }

    /// Como refazer o codificador que travou ou perdeu a placa. Sem isto, a falha dele encerra o que estiver ligado.
    pub fn with_new_encoder(mut self, new_encoder: NewEncoder) -> Self {
        self.new_encoder = Some(new_encoder);
        self
    }

    pub fn handle(&mut self, request: Request) -> Result<(), Error> {
        match request {
            Request::StartRecording if self.recording.is_none() => self.start_recording()?,
            Request::StartRecording => {}
            Request::StopRecording => self.stop_recording()?,
            Request::ReplayOn if self.replay.is_none() => self.start_replay(false)?,
            Request::ReplayOn => {}
            Request::ReplayOff => {
                if self.stop_replay() {
                    self.notices.push(Notice::ReplayOff);
                }
            }
            Request::SaveReplay => self.save_replay()?,
            Request::Trim { source, from, to } => {
                let path = (self.new_path)();
                self.disk.send(Job::Copy(Box::new(move |pause| match trim(&source, &path, from, to, pause) {
                    Ok(path) => Outcome::Saved(path),
                    Err(error) => Outcome::Refused(context("cortar o vídeo", error)),
                })));
            }
            Request::SwitchMethod(choice) => {
                self.config.capture.choice = choice;
                self.source.select(choice);
            }
            Request::Mic(on) => {
                self.config.audio.microphone = on;
                if let Some(microphone) = self.sound.as_mut().and_then(|sound| sound.microphone.as_mut()).filter(|_| !on) {
                    microphone.close();
                    self.voice.restart();
                }
            }
            Request::Apply(config) => {
                let AudioConfig { system_volume, microphone_volume, microphone_boost_db, voice, .. } = config.audio;
                self.config.audio =
                    AudioConfig { system_volume, microphone_volume, microphone_boost_db, voice, ..self.config.audio.clone() };
                let audio = self.audio();
                self.takes().for_each(|take| take.set_levels(&audio));
            }
            Request::Quit => {
                let stopped = self.stop_recording();
                self.stop_replay();
                self.disk.finish();
                return self.collect().and(stopped);
            }
        }
        Ok(())
    }

    /// Espera o próximo quadro, grava se for o caso e conta o que aconteceu desde o passo anterior.
    ///
    /// Um erro aqui já foi tratado da melhor forma possível. O motor continua valendo, e o `snapshot` diz o que segue ligado.
    pub fn step(&mut self) -> Result<Vec<Event>, Error> {
        let now = self.clock.now();
        if self.overslept(now) {
            let restarted = self.restart(RestartReason::ClockJumped, None);
            // Os tiques de quando o computador dormia não são quadros perdidos.
            self.last = None;
            restarted?;
        }
        self.blocked = 0;
        let index = pacing::next_index(self.last, now, self.config.fps);
        let due = pacing::tick_of(index, self.config.fps);
        self.clock.sleep_until(due);
        let skipped = self.last.map_or(0, |last| index - last - 1);
        let filmed = if self.active() { self.film(index, due, skipped) } else { Ok(()) };
        self.last = Some(index);
        self.hear(Tick::MAX);
        match filmed {
            Err(error) => self.restart(RestartReason::DeviceLost, Some(error))?,
            Ok(()) if self.mute_since.is_some_and(|since| due - since >= MUTE_LIMIT) => {
                let error = Error::Encoder("nenhum pacote saiu em 5 segundos".into());
                self.restart(RestartReason::EncoderStalled, Some(error))?;
            }
            Ok(()) => {}
        }
        self.settle();
        self.collect()?;
        self.report_dropped(due);
        self.notices.append(&mut self.source.take_notices());

        let snapshot = Event::Snapshot(Box::new(self.snapshot()));
        Ok(self.notices.drain(..).map(Event::Notice).chain([snapshot]).collect())
    }

    pub fn snapshot(&self) -> Snapshot {
        let length = |take: &Take| take.start.map_or(0, |start| self.end() - start);
        Snapshot {
            replay: self.replay.as_ref().map(|replay| {
                let unsaved = self.end().saturating_sub(replay.saved).max(0);
                length(&replay.take).min(replay.window).min(unsaved)
            }),
            recording: self.recording.as_ref().map(|recording| length(&recording.take)),
            size: self.source.size(),
            frames: self.frames,
            capture: self.source.status(),
            config: self.config.clone(),
        }
    }

    /// Nada ligado e nada por escrever: largar o motor agora não perde nada.
    pub fn is_idle(&self) -> bool {
        !self.active() && self.disk.is_idle()
    }

    /// Os avisos que um passo com erro não chegou a devolver.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        mem::take(&mut self.notices)
    }

    /// A imagem de agora. `None` enquanto a captura ainda não tem nenhuma: vale perguntar de novo.
    pub fn picture(&mut self) -> Result<Option<Frame>, Error> {
        if self.active() {
            return Ok(self.frame.clone());
        }
        self.source.resend();
        self.source.latest(self.clock.now())
    }

    fn active(&self) -> bool {
        self.recording.is_some() || self.replay.is_some()
    }

    fn takes(&mut self) -> impl Iterator<Item = &mut Take> {
        let recording = self.recording.iter_mut().map(|recording| &mut recording.take);
        recording.chain(self.replay.iter_mut().map(|replay| &mut replay.take))
    }

    /// O microfone pode ligar no meio. Se há um, a trilha dele existe desde o começo, em silêncio enquanto está desligado.
    fn audio(&self) -> AudioConfig {
        let microphone = self.sound.as_ref().is_some_and(|sound| sound.microphone.is_some());
        AudioConfig { microphone, ..self.config.audio.clone() }
    }

    /// Prepara o som de quem vai começar. O primeiro quadro dele vem no próximo tique.
    fn new_take(&mut self) -> Result<Take, Error> {
        let tracks = Mixer::tracks(&self.audio());
        let encoders = match &mut self.sound {
            Some(sound) => tracks.iter().map(|&track| (sound.new_encoder)(track)).collect::<Result<_, _>>()?,
            None => Vec::new(),
        };
        if !self.active() {
            // A imagem da gravação anterior não abre esta: a captura ficou parada desde então.
            self.frame = None;
            self.mute_since = None;
            let now = self.clock.now();
            // O tempo parado também não é quadro perdido. O número já usado não volta: o codificador pode ter um pacote dele.
            self.last = self.last.map(|last| last.max(pacing::next_index(None, now, self.config.fps).saturating_sub(1)));
            self.source.resend();
            // Abre os dispositivos agora, e não depois do primeiro quadro. O som de antes dele não é desta gravação.
            self.listen(now);
        }
        self.capture_failed = false;
        Ok(Take::new(encoders))
    }

    fn start_recording(&mut self) -> Result<(), Error> {
        let take = self.new_take()?;
        self.recording = Some(Recording { path: (self.new_path)(), take, opened: false, early: Vec::new() });
        Ok(())
    }

    /// `ReplayOn` só sai quando o disco confirma: sem espaço, nada liga.
    fn start_replay(&mut self, announced: bool) -> Result<(), Error> {
        let take = self.new_take()?;
        let seconds = size::replay_length(self.config.replay_seconds);
        let window = Tick::from(seconds) * SECOND;
        self.disk.send(Job::OpenReplay(Opening {
            temporary: self.config.folders.temporary.clone().unwrap_or_else(env::temp_dir),
            window,
            needed: size::replay_space(seconds, self.config.bitrate_mbps),
            codec: self.encoder.codec().codec,
        }));
        self.replay = Some(Replaying { take, window, saved: Tick::MIN, announced });
        Ok(())
    }

    /// Devolve `false` se já estava desligado. Um salvamento em curso segue até o fim.
    fn stop_replay(&mut self) -> bool {
        let stopped = self.replay.take().is_some();
        if stopped {
            self.disk.send(Job::CloseReplay);
        }
        stopped
    }

    /// Quem apertou a tecla sabe na hora: o disco pode levar meio minuto para copiar tudo.
    fn save_replay(&mut self) -> Result<(), Error> {
        let end = self.end();
        let Some(replay) = &self.replay else {
            self.notices.push(Notice::ReplayOff);
            return Ok(());
        };
        // A tecla apertada duas vezes seguidas: o vídeo desse momento já está sendo salvo.
        if end.saturating_sub(replay.saved) < SECOND {
            return Ok(());
        }
        let start = Start {
            path: (self.new_path)(),
            video: self.encoder.codec(),
            fps: self.config.fps,
            sound: replay.take.tracks(&self.audio()),
            at: 0,
        };
        self.disk.send(Job::SaveReplay(start));
        if let Some(replay) = &mut self.replay {
            replay.saved = end;
        }
        self.notices.push(Notice::ReplaySaving);
        Ok(())
    }

    /// O computador dormiu? Tempo parado esperando o disco não conta.
    fn overslept(&mut self, now: Tick) -> bool {
        let late = self.last.map_or(0, |last| now - pacing::tick_of(last + 1, self.config.fps) - self.blocked);
        late > CLOCK_JUMP && self.takes().any(|take| take.start.is_some())
    }

    /// Fecha o que estava aberto e recomeça: a gravação em outro arquivo, o replay do zero.
    ///
    /// Com `failure` o codificador não serve mais. Se não há como fazer outro, tudo acaba aqui, e o erro volta.
    fn restart(&mut self, reason: RestartReason, failure: Option<Error>) -> Result<(), Error> {
        let replaying = self.replay.as_ref().map(|replay| replay.announced);
        self.stop_replay();
        let recording = self.recording.is_some();
        if let Err(error) = self.stop_recording() {
            tracing::error!("encerrar a gravação: {error}");
        }
        self.mute_since = None;
        let restarted = self.renew_encoder(failure).and_then(|()| {
            if recording {
                self.start_recording()?;
            }
            replaying.map_or(Ok(()), |announced| self.start_replay(announced))
        });
        match &restarted {
            Ok(()) => self.notices.push(Notice::Restarted { reason }),
            Err(_) if replaying == Some(true) && self.replay.is_none() => self.notices.push(Notice::ReplayOff),
            Err(_) => {}
        }
        restarted
    }

    fn renew_encoder(&mut self, failure: Option<Error>) -> Result<(), Error> {
        let Some(error) = failure else { return Ok(()) };
        let Some(new_encoder) = self.new_encoder.as_mut().filter(|_| self.delivered) else { return Err(error) };
        tracing::error!("o codificador vai ser refeito: {error}");
        self.encoder = new_encoder()?;
        self.delivered = false;
        Ok(())
    }

    fn film(&mut self, index: u64, due: Tick, skipped: u64) -> Result<(), Error> {
        self.frames.skipped += skipped;
        let captured = self.capture(due);
        let repeats = captured.is_none();
        self.frame = captured.or(self.frame.take());
        if self.frame.is_none() {
            return Ok(());
        }
        if pacing::must_skip(self.disk.waiting(), self.disk.limit()) {
            self.frames.skipped += 1;
            self.dropped.get_or_insert((0, due)).0 += 1;
            self.mute_since = None;
            return Ok(());
        }
        self.frames.repeated += u64::from(repeats);
        let starts = self.takes().any(|take| take.start.is_none());
        let key = starts || pacing::starts_second(self.encoded, index, self.config.fps);
        let audio = self.audio();
        self.takes().for_each(|take| take.begin(due, &audio));
        let Some(frame) = &self.frame else { return Ok(()) };
        let packets = self.encoder.encode(frame, index, key)?;
        self.encoded = Some(index);
        self.frames.encoded += 1;
        if packets.is_empty() {
            self.mute_since.get_or_insert(due);
        } else {
            (self.mute_since, self.delivered) = (None, true);
        }
        self.write_video(packets);
        Ok(())
    }

    /// Falha da captura nunca encerra a gravação: vira aviso, e o próximo quadro tenta de novo. Só imagem prova que voltou.
    fn capture(&mut self, due: Tick) -> Option<Frame> {
        let (width, height) = self.source.size();
        let result = self.source.latest(due).and_then(|frame| match frame {
            // O codificador nasceu num tamanho só. Imagem de outro o derrubaria, e a gravação junto.
            Some(frame) if (frame.width, frame.height) != (width, height) => {
                Err(Error::Capture(format!("a tela mudou de {width} × {height} para {} × {}", frame.width, frame.height)))
            }
            frame => Ok(frame),
        });
        match &result {
            Err(error) if !self.capture_failed => {
                self.capture_failed = true;
                self.notices.push(Notice::CaptureFailed { reason: error.to_string() });
            }
            Ok(Some(_)) if self.capture_failed => {
                self.capture_failed = false;
                self.notices.push(Notice::CaptureRecovered);
            }
            _ => {}
        }
        result.ok().flatten()
    }

    /// Lê os dispositivos uma vez e dá o som a quem estiver ligado. Sem ninguém, eles ficam soltos: microfone aberto à toa assusta.
    ///
    /// Depois de uma suspensão o fim da gravação está horas atrás, e o som de agora não é dela: vale só o de antes de `recording_end`.
    fn hear(&mut self, recording_end: Tick) {
        if !self.active() {
            let Some(sound) = &mut self.sound else { return };
            sound.system.close();
            self.voice.restart();
            return sound.microphone.iter_mut().for_each(|microphone| microphone.close());
        }
        let now = self.clock.now();
        let blocks = self.listen(now);
        let until = now - SOUND_LATENESS;
        let recording = self.recording.as_mut().map(|recording| {
            let blocks = blocks.iter().filter(|(_, block)| block.at < recording_end);
            recording.take.hear(blocks, until.min(recording_end))
        });
        self.write_recording_sound(recording.unwrap_or_default());
        let replay = self.replay.as_mut().map(|replay| replay.take.hear(blocks.iter(), until));
        for packet in replay.unwrap_or_default() {
            self.disk.send(Job::Packet { packet, recording: false, replay: true });
        }
    }

    fn listen(&mut self, now: Tick) -> Vec<(Track, PcmBlock)> {
        let Some(sound) = &mut self.sound else { return Vec::new() };
        let mut blocks = Vec::new();
        let microphone = sound.microphone.as_mut().filter(|_| self.config.audio.microphone).map(|source| (Track::Microphone, source));
        for (track, source) in [(Track::System, &mut sound.system)].into_iter().chain(microphone) {
            loop {
                match source.read() {
                    // Carimbo no futuro é erro do dispositivo, e viraria um silêncio sem fim.
                    Ok(Some(block)) => {
                        let block = PcmBlock { at: block.at.min(now), ..block };
                        let heard =
                            if track == Track::Microphone { self.voice.clean(block, &self.config.audio.voice) } else { Some(block) };
                        blocks.extend(heard.map(|block| (track, block)));
                    }
                    Ok(None) => break,
                    Err(error) => {
                        // Dispositivo que falha vira silêncio. A gravação segue.
                        tracing::warn!("som: {error}");
                        break;
                    }
                }
            }
        }
        blocks
    }

    fn write_recording_sound(&mut self, packets: Vec<Packet>) {
        let Some(recording) = &mut self.recording else { return };
        if !recording.opened {
            return recording.early.extend(packets);
        }
        packets.into_iter().for_each(|packet| self.disk.send(Job::Packet { packet, recording: true, replay: false }));
    }

    /// Um codificador, dois destinos. Cada um só aceita o que é do seu começo em diante.
    fn write_video(&mut self, packets: Vec<Packet>) {
        let audio = self.audio();
        for packet in packets {
            let replay = self.replay.as_ref().is_some_and(|replay| replay.take.wants(&packet));
            let mut early = Vec::new();
            let recording = self.recording.as_mut().filter(|recording| recording.take.wants(&packet));
            if let Some(recording) = recording.filter(|recording| !recording.opened) {
                recording.opened = true;
                early = mem::take(&mut recording.early);
                self.disk.send(Job::Start(Start {
                    path: recording.path.clone(),
                    video: self.encoder.codec(),
                    fps: self.config.fps,
                    sound: recording.take.tracks(&audio),
                    at: packet.pts,
                }));
            }
            let recording = self.recording.as_ref().is_some_and(|recording| recording.take.wants(&packet));
            let before = self.clock.now();
            self.disk.send(Job::Packet { packet, recording, replay });
            self.blocked += self.clock.now() - before;
            self.write_recording_sound(early);
        }
    }

    /// Tira tudo dos codificadores e manda finalizar. O arquivo fica pronto quando chega `RecordingSaved`.
    fn stop_recording(&mut self) -> Result<(), Error> {
        let Some(start) = self.recording.as_ref().map(|recording| recording.take.start) else { return Ok(()) };
        if start.is_none() {
            self.recording = None;
            return Err(Error::Capture("nenhum quadro chegou, e nada foi gravado".into()));
        }
        let end = self.end();
        // O último quadro ainda está na tela, e o som dele ainda está chegando.
        self.clock.sleep_until(end);
        self.hear(end);
        let flushed = self.encoder.flush().map(|packets| self.write_video(packets));
        // Depois de esvaziado, o codificador recomeça do zero, e o replay pode estar ligado.
        self.encoded = None;
        let rest = self.recording.as_mut().map(|recording| recording.take.finish(end));
        self.write_recording_sound(rest.unwrap_or_default());
        let opened = self.recording.take().is_some_and(|recording| recording.opened);
        self.disk.send(Job::Finish(end));
        self.settle();
        if let Some((count, _)) = self.dropped.take() {
            self.notices.push(Notice::FramesDropped { count });
        }
        flushed?;
        if opened { Ok(()) } else { Err(Error::Encoder("nenhum quadro saiu do codificador, e nada foi gravado".into())) }
    }

    /// No relógio simulado o disco acompanha o motor passo a passo.
    fn settle(&self) {
        if self.clock.simulated() {
            self.disk.drain();
        }
    }

    /// O que a thread de escrita contou. Só o erro da gravação em curso a encerra; o de uma anterior é só contado.
    fn collect(&mut self) -> Result<(), Error> {
        let mut failures = Vec::new();
        for outcome in self.disk.outcomes() {
            match outcome {
                Outcome::Started => self.notices.push(Notice::RecordingStarted),
                Outcome::Saved(path) => self.notices.push(Notice::RecordingSaved { path }),
                Outcome::ReplayNotSaved(error) => {
                    if let Some(replay) = &mut self.replay {
                        replay.saved = Tick::MIN;
                    }
                    self.disk.send(Job::ForgetSaved);
                    failures.extend(error);
                }
                Outcome::ReplaySaved(path, length) => self.notices.push(Notice::ReplaySaved { path, length }),
                Outcome::NoSpace { needed, free } => self.notices.push(Notice::NoSpace { needed, free }),
                Outcome::ReplayStarted => {
                    let known = self.replay.as_mut().is_none_or(|replay| mem::replace(&mut replay.announced, true));
                    self.notices.extend((!known).then_some(Notice::ReplayOn));
                }
                Outcome::ReplayEnded => self.lose_replay(),
                Outcome::Refused(error) => failures.push(error),
                Outcome::Failed(Some(path), error) => {
                    self.recording.take_if(|recording| path == recording.path);
                    failures.push(error);
                }
                // A thread do disco parou: nada mais é escrito.
                Outcome::Failed(None, error) => {
                    self.recording = None;
                    self.lose_replay();
                    failures.push(error);
                }
            }
        }
        let last = failures.pop();
        failures.iter().for_each(|error| tracing::error!("{error}"));
        last.map_or(Ok(()), Err)
    }

    /// O disco já largou o replay. Quem nunca soube que ele ligou não precisa saber que desligou.
    fn lose_replay(&mut self) {
        let announced = self.replay.as_ref().is_some_and(|replay| replay.announced);
        self.stop_replay();
        self.notices.extend(announced.then_some(Notice::ReplayOff));
    }

    fn report_dropped(&mut self, now: Tick) {
        if let Some((count, _)) = self.dropped.take_if(|(_, since)| now - *since >= DROPPED_WINDOW) {
            self.notices.push(Notice::FramesDropped { count });
        }
    }

    /// Instante em que o último quadro sai da tela.
    fn end(&self) -> Tick {
        pacing::tick_of(self.last.map_or(0, |last| last + 1), self.config.fps)
    }
}
