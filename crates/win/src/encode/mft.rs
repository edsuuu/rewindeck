//! O que o vídeo e o som têm em comum no Media Foundation: mandar amostra, esperar e receber.

use std::{
    mem::ManuallyDrop,
    ptr, slice, thread,
    time::{Duration, Instant},
};

use rewindeck_core::contract::{Error, Tick};
use windows::{
    Win32::{Foundation::S_OK, Media::MediaFoundation::*, System::Com::CoTaskMemFree},
    core::{GUID, Interface, PWSTR},
};

use crate::encoder_error;

/// Quanto esperar por um codificador de hardware que parou de avisar.
const LIMIT: Duration = Duration::from_secs(5);
/// Quanto um codificador da placa já fechado espera para ser solto. Com 50 ms já não caía; a folga é para máquina ocupada.
const RELEASE: Duration = Duration::from_secs(1);
/// Para quem não diz de quanto espaço precisa na saída. Um quadro de AAC não passa de 1.536 bytes.
const SMALLEST_OUTPUT: u32 = 16 * 1024;

/// Os conversores desta máquina para o formato pedido, na ordem que o Windows prefere.
pub fn list(
    category: GUID,
    kinds: MFT_ENUM_FLAG,
    major: GUID,
    input: Option<GUID>,
    output: Option<GUID>,
) -> Result<Vec<IMFActivate>, Error> {
    let register = |format: Option<GUID>| format.map(|format| MFT_REGISTER_TYPE_INFO { guidMajorType: major, guidSubtype: format });
    let (input, output) = (register(input), register(output));
    let (mut list, mut count) = (ptr::null_mut::<Option<IMFActivate>>(), 0);
    // SAFETY: em sucesso, `list` aponta para `count` itens alocados pelo Windows. Cada item sai dali uma vez,
    // com a posse, e a memória da lista é devolvida em seguida.
    unsafe {
        MFTEnumEx(category, kinds, input.as_ref().map(ptr::from_ref), output.as_ref().map(ptr::from_ref), &mut list, &mut count)
            .map_err(encoder_error("MFTEnumEx"))?;
        let found = (0..count as usize).filter_map(|index| list.add(index).read()).collect();
        CoTaskMemFree(Some(list.cast_const().cast()));
        Ok(found)
    }
}

pub fn friendly_name(activate: &IMFActivate) -> String {
    let (mut name, mut length) = (PWSTR::null(), 0);
    // SAFETY: em sucesso, `name` é um texto terminado em zero que passa a ser nosso.
    unsafe {
        if activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name, &mut length).is_err() {
            return "sem nome".into();
        }
        let text = String::from_utf16_lossy(slice::from_raw_parts(name.0, length as usize));
        CoTaskMemFree(Some(name.0.cast_const().cast()));
        text
    }
}

/// Um codificador ou decodificador. O de software responde na hora; o de hardware avisa quando quer mais e quando tem algo pronto.
pub struct Mft {
    pub transform: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    /// Quantas amostras o de hardware já pediu e ainda não recebeu.
    wanted: u32,
    /// Recebeu amostra desde que foi esvaziado.
    fed: bool,
    drained: bool,
}

// SAFETY: criado no modelo COM de várias threads, e só uma o usa por vez.
unsafe impl Send for Mft {}

impl Mft {
    pub fn open(activate: &IMFActivate) -> Result<Self, Error> {
        // SAFETY: chamadas COM sobre objetos vivos.
        unsafe {
            let transform: IMFTransform = activate.ActivateObject().map_err(encoder_error("ActivateObject"))?;
            // Os de hardware só funcionam depois que alguém promete tratar os avisos.
            let attributes =
                transform.GetAttributes().ok().filter(|attributes| attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0);
            let events = match attributes {
                Some(attributes) => {
                    attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).map_err(encoder_error("MF_TRANSFORM_ASYNC_UNLOCK"))?;
                    Some(transform.cast().map_err(encoder_error("IMFMediaEventGenerator"))?)
                }
                None => None,
            };
            Ok(Self { transform, events, wanted: 0, fed: false, drained: false })
        }
    }

    /// Depois dos formatos de entrada e de saída.
    pub fn start(&self) -> Result<(), Error> {
        self.tell(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING)?;
        self.tell(MFT_MESSAGE_NOTIFY_START_OF_STREAM)
    }

    /// Devolve o que já estiver pronto, que pode ser de amostras anteriores.
    pub fn send(&mut self, sample: &IMFSample) -> Result<Vec<IMFSample>, Error> {
        let mut outputs = Vec::new();
        if self.events.is_some() {
            self.wait(&mut outputs, |mft| mft.wanted > 0)?;
            self.wanted -= 1;
        }
        // SAFETY: amostra viva. A entrada nunca está cheia: a saída é esvaziada a cada amostra, e o de hardware acabou de pedir.
        unsafe { self.transform.ProcessInput(0, sample, 0) }.map_err(encoder_error("ProcessInput"))?;
        self.fed = true;
        self.listen(&mut outputs)?;
        Ok(outputs)
    }

    /// Tira tudo que ainda está dentro. Depois disso ele aceita amostras de novo.
    pub fn drain(&mut self) -> Result<Vec<IMFSample>, Error> {
        let mut outputs = Vec::new();
        // Codificador de placa pode nunca responder que esvaziou o que estava vazio.
        if !std::mem::take(&mut self.fed) {
            return Ok(outputs);
        }
        self.drained = false;
        self.tell(MFT_MESSAGE_NOTIFY_END_OF_STREAM)?;
        self.tell(MFT_MESSAGE_COMMAND_DRAIN)?;
        self.wait(&mut outputs, |mft| mft.drained)?;
        self.wanted = 0;
        self.tell(MFT_MESSAGE_NOTIFY_START_OF_STREAM)?;
        Ok(outputs)
    }

    fn tell(&self, message: MFT_MESSAGE_TYPE) -> Result<(), Error> {
        // SAFETY: nenhuma destas mensagens leva ponteiro.
        unsafe { self.transform.ProcessMessage(message, 0) }.map_err(encoder_error("ProcessMessage"))
    }

    fn wait(&mut self, outputs: &mut Vec<IMFSample>, done: impl Fn(&Self) -> bool) -> Result<(), Error> {
        let start = Instant::now();
        loop {
            self.listen(outputs)?;
            if self.events.is_none() || done(self) {
                return Ok(());
            }
            if start.elapsed() > LIMIT {
                return Err(Error::Encoder("o codificador da placa parou de responder".into()));
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Recolhe o que está pronto, sem esperar.
    fn listen(&mut self, outputs: &mut Vec<IMFSample>) -> Result<(), Error> {
        let Some(events) = self.events.clone() else {
            while let Some(sample) = self.output()? {
                outputs.push(sample);
            }
            return Ok(());
        };
        loop {
            // SAFETY: chamadas COM sobre objetos vivos.
            let (kind, status) = unsafe {
                let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                    event => event.map_err(encoder_error("GetEvent"))?,
                };
                let kind = event.GetType().map_err(encoder_error("IMFMediaEvent"))?;
                (MF_EVENT_TYPE(kind as i32), event.GetStatus().unwrap_or(S_OK))
            };
            status.ok().map_err(encoder_error("IMFMediaEvent"))?;
            if kind == METransformNeedInput {
                self.wanted += 1;
            } else if kind == METransformHaveOutput {
                outputs.extend(self.output()?);
            } else if kind == METransformDrainComplete {
                self.drained = true;
            }
        }
    }

    fn output(&self) -> Result<Option<IMFSample>, Error> {
        loop {
            // SAFETY: a amostra de saída é nossa quando o codificador não traz a dele. Os dois campos `ManuallyDrop`
            // são retirados uma vez, com sucesso ou com erro, então nada vaza e nada é solto duas vezes.
            let (result, sample) = unsafe {
                let stream = self.transform.GetOutputStreamInfo(0).map_err(encoder_error("GetOutputStreamInfo"))?;
                let provided = stream.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
                let empty = || {
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&MFCreateMemoryBuffer(stream.cbSize.max(SMALLEST_OUTPUT))?)?;
                    Ok(sample)
                };
                let ours = if provided { None } else { Some(empty().map_err(encoder_error("IMFSample"))?) };
                let mut buffers = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(ours), ..Default::default() }];
                let mut status = 0;
                let result = self.transform.ProcessOutput(0, &mut buffers, &mut status);
                let [mut buffer] = buffers;
                drop(ManuallyDrop::take(&mut buffer.pEvents));
                (result, ManuallyDrop::take(&mut buffer.pSample))
            };
            match result {
                Ok(()) => return Ok(sample),
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.accept_change()?,
                Err(error) => return Err(encoder_error("ProcessOutput")(error)),
            }
            // O de hardware avisa de novo quando a saída no formato novo estiver pronta.
            if self.events.is_some() {
                return Ok(None);
            }
        }
    }

    /// O formato da saída mudou em algum detalhe. A primeira oferta é a que ele quer usar.
    fn accept_change(&self) -> Result<(), Error> {
        // SAFETY: chamadas COM sobre objetos vivos.
        let accept = || unsafe { self.transform.SetOutputType(0, &self.transform.GetOutputAvailableType(0, 0)?, 0) };
        accept().map_err(encoder_error("MF_E_TRANSFORM_STREAM_CHANGE"))
    }
}

/// Um codificador já fechado, que ainda não pode ser liberado.
struct Closed(IMFTransform);

// SAFETY: criado no modelo COM de várias threads, e a thread que o recebe só o solta.
unsafe impl Send for Closed {}

impl Closed {
    fn release(self) {
        drop(self.0);
    }
}

impl Drop for Mft {
    /// O da placa trabalha em threads do Windows. O da NVIDIA ainda mexe na própria memória logo depois de dizer que fechou, e solto
    /// nessa hora derruba o processo. Então ele fecha agora, e outra thread o solta mais tarde.
    fn drop(&mut self) {
        if self.events.is_none() {
            return;
        }
        // SAFETY: chamada COM sobre um objeto vivo.
        if let Err(error) = unsafe { self.transform.cast::<IMFShutdown>().and_then(|transform| transform.Shutdown()) } {
            tracing::debug!("fechar o codificador da placa: {error}");
        }
        let closed = Closed(self.transform.clone());
        thread::spawn(move || {
            thread::sleep(RELEASE);
            closed.release();
        });
    }
}

/// Bytes na memória como entrada.
pub fn sample(bytes: &[u8], start: Tick, duration: Tick) -> Result<IMFSample, Error> {
    let fill = || {
        // SAFETY: o buffer tem `bytes.len()` bytes e só é escrito entre `Lock` e `Unlock`.
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut target = ptr::null_mut();
            buffer.Lock(&mut target, None, None)?;
            ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            wrap(&buffer, start, duration)
        }
    };
    fill().map_err(encoder_error("IMFSample"))
}

pub fn wrap(buffer: &IMFMediaBuffer, start: Tick, duration: Tick) -> windows::core::Result<IMFSample> {
    // SAFETY: chamadas COM sobre objetos vivos.
    unsafe {
        let sample = MFCreateSample()?;
        sample.AddBuffer(buffer)?;
        sample.SetSampleTime(start)?;
        sample.SetSampleDuration(duration)?;
        Ok(sample)
    }
}

pub fn bytes(sample: &IMFSample) -> Result<Vec<u8>, Error> {
    let read = || {
        // SAFETY: `length` bytes são válidos entre `Lock` e `Unlock`, e a cópia termina antes de soltar.
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut bytes, mut length) = (ptr::null_mut(), 0);
            buffer.Lock(&mut bytes, None, Some(&mut length))?;
            let data = slice::from_raw_parts(bytes, length as usize).to_vec();
            buffer.Unlock()?;
            Ok(data)
        }
    };
    read().map_err(encoder_error("IMFSample"))
}
