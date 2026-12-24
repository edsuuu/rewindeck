//! Dispositivos de som.

use std::sync::Arc;

use rewindeck_core::{
    audio::{self, PcmBlock},
    contract::{Error, SECOND, Tick},
};
use rewindeck_engine::sources::{AudioSource, Clock};
use wasapi::{AudioCaptureClient, AudioClient, Device, DeviceEnumerator, Direction, SampleType, StreamMode, WasapiError, WaveFormat};

use crate::clock::SystemClock;

/// Sem o nome dos dispositivos: fone sem fio costuma levar o nome da pessoa.
pub struct Devices {
    pub count: u32,
    /// Amostras por segundo e canais do dispositivo padrão.
    pub default_format: Option<(u32, u16)>,
}

pub fn outputs() -> Result<Devices, WasapiError> {
    devices(Direction::Render)
}

pub fn inputs() -> Result<Devices, WasapiError> {
    devices(Direction::Capture)
}

fn devices(direction: Direction) -> Result<Devices, WasapiError> {
    let enumerator = DeviceEnumerator::new()?;
    let count = enumerator.get_device_collection(direction)?.get_nbr_devices()?;
    let default = enumerator.get_default_device(direction).and_then(|device| device.get_device_format());
    Ok(Devices { count, default_format: default.ok().map(|format| (format.get_samplespersec(), format.get_nchannels())) })
}

/// Quanto o Windows guarda enquanto o motor está ocupado.
const BUFFER: Tick = 2 * SECOND;
/// De quanto em quanto tempo o dispositivo padrão é conferido.
const CHECK: Tick = SECOND;

/// O dispositivo padrão, sempre em 48 kHz estéreo: quem converte é o Windows. Se o padrão muda ou o dispositivo some,
/// a leitura continua no novo, e o motor preenche o buraco com silêncio.
pub struct DefaultDevice {
    clock: Arc<SystemClock>,
    direction: Direction,
    stream: Option<Stream>,
    check_at: Tick,
    /// O último erro de abertura, para o log não repetir o mesmo a cada segundo.
    failure: String,
}

struct Stream {
    id: String,
    client: AudioClient,
    capture: AudioCaptureClient,
    bytes: Vec<u8>,
}

// SAFETY: os objetos do WASAPI são criados no modelo COM de várias threads, e só uma os usa por vez.
unsafe impl Send for Stream {}

impl DefaultDevice {
    /// Tudo que o computador toca.
    pub fn system(clock: Arc<SystemClock>) -> Self {
        Self::new(clock, Direction::Render)
    }

    pub fn microphone(clock: Arc<SystemClock>) -> Self {
        Self::new(clock, Direction::Capture)
    }

    fn new(clock: Arc<SystemClock>, direction: Direction) -> Self {
        Self { clock, direction, stream: None, check_at: Tick::MIN, failure: String::new() }
    }

    /// Abre o dispositivo padrão se ele não é o que já está aberto.
    fn follow_default(&mut self) -> Result<(), WasapiError> {
        let device = DeviceEnumerator::new()?.get_default_device(self.direction)?;
        let id = device.get_id()?;
        if self.stream.as_ref().is_some_and(|stream| stream.id == id) {
            return Ok(());
        }
        self.stream = None;
        self.stream = Some(Stream::open(&device, id)?);
        Ok(())
    }
}

impl Stream {
    fn open(device: &Device, id: String) -> Result<Self, WasapiError> {
        let mut client = device.get_iaudioclient()?;
        let format = WaveFormat::new(32, 32, SampleType::Float, audio::RATE as usize, 2, None);
        let mode = StreamMode::PollingShared { autoconvert: true, buffer_duration_hns: BUFFER };
        // Ler de um dispositivo de saída é gravar o que ele toca.
        client.initialize_client(&format, Direction::Capture, mode, None)?;
        let capture = client.get_audiocaptureclient()?;
        let bytes = vec![0; client.get_buffer_size()? as usize * format.get_blockalign() as usize];
        client.start_stream()?;
        Ok(Self { id, client, capture, bytes })
    }

    fn read(&mut self, clock: &SystemClock) -> Result<Option<PcmBlock>, WasapiError> {
        if self.capture.get_next_packet_size()?.unwrap_or(0) == 0 {
            return Ok(None);
        }
        let (frames, info) = self.capture.read_from_device(&mut self.bytes)?;
        let bytes = &self.bytes[..frames as usize * 8];
        let samples = bytes.as_chunks::<4>().0.iter().map(|sample| f32::from_le_bytes(*sample)).collect();
        // Sem carimbo, o bloco acabou de ser gravado.
        let guessed = clock.now() - audio::tick_of(u64::from(frames));
        let at = if info.flags.timestamp_error { guessed } else { clock.from_system(info.timestamp as i64) };
        Ok(Some(PcmBlock { at, samples, discontinuity: info.flags.data_discontinuity }))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Err(error) = self.client.stop_stream() {
            tracing::debug!("parar o dispositivo de som: {error}");
        }
    }
}

impl AudioSource for DefaultDevice {
    fn read(&mut self) -> Result<Option<PcmBlock>, Error> {
        let now = self.clock.now();
        if now >= self.check_at {
            self.check_at = now + CHECK;
            let failure = self.follow_default().err().map(|error| error.to_string()).unwrap_or_default();
            if failure != self.failure && !failure.is_empty() {
                tracing::warn!("abrir o dispositivo de som: {failure}");
            }
            self.failure = failure;
        }
        let Some(stream) = &mut self.stream else { return Ok(None) };
        stream.read(&self.clock).map_err(|error| {
            self.stream = None;
            self.check_at = now;
            Error::Capture(format!("dispositivo de som: {error}"))
        })
    }

    fn close(&mut self) {
        self.stream = None;
        self.check_at = Tick::MIN;
    }
}
