//! Do fluxo elementar do codificador para o jeito que o MP4 guarda.

use mp4_atom::{
    Audio, Av01, Av1c, Avc1, Avcc, Codec as SampleEntry, Esds, Hvc1, HvcCArray, Hvcc, Ipcm, Mp4a, PcmC, Visual,
    esds::{DecoderConfig, DecoderSpecific, EsDescriptor, SLConfig},
};
use rewindeck_core::{
    audio,
    contract::{Codec, Error},
};

use super::invalid;
use crate::sources::{AudioCodec, CodecConfig};

const START_CODE: [u8; 4] = [0, 0, 0, 1];
/// Tipos de caixa do AV1, `obu_type` na norma.
const AV1_SEQUENCE: u8 = 1;
const AV1_DELIMITER: u8 = 2;
const AV1_PADDING: u8 = 15;

/// Unidades de um fluxo com códigos de início. O zero antes do código seguinte não faz parte da unidade.
fn units(stream: &[u8]) -> Vec<&[u8]> {
    let codes: Vec<usize> = stream.windows(3).enumerate().filter(|(_, bytes)| *bytes == [0, 0, 1]).map(|(at, _)| at).collect();
    let ends = codes.iter().skip(1).copied().chain([stream.len()]);
    let mut units: Vec<&[u8]> = codes.iter().zip(ends).map(|(&code, end)| &stream[code + 3..end]).collect();
    for unit in &mut units {
        while let Some((0, rest)) = unit.split_last() {
            *unit = rest;
        }
    }
    units.retain(|unit| !unit.is_empty());
    units
}

/// As caixas de um fluxo AV1 com o tipo de cada uma. A última pode vir sem tamanho e vai até o fim.
fn boxes(mut stream: &[u8]) -> Result<Vec<(u8, &[u8])>, Error> {
    let broken = || Error::Encoder("fluxo AV1 cortado".into());
    let mut boxes = Vec::new();
    while let Some(&header) = stream.first() {
        let start = if header & 0b100 == 0 { 1 } else { 2 };
        let mut end = stream.len();
        if header & 0b10 != 0 {
            let (size, length) = leb128(stream.get(start..).ok_or_else(broken)?).ok_or_else(broken)?;
            end = usize::try_from(size).ok().and_then(|size| size.checked_add(start + length)).ok_or_else(broken)?;
        }
        let (whole, rest) = stream.split_at_checked(end).ok_or_else(broken)?;
        boxes.push((header >> 3 & 0b1111, whole));
        stream = rest;
    }
    Ok(boxes)
}

/// O número e quantos bytes ele ocupa.
fn leb128(bytes: &[u8]) -> Option<(u64, usize)> {
    let length = bytes.iter().take(8).position(|byte| byte & 0x80 == 0)? + 1;
    Some((bytes[..length].iter().rev().fold(0, |value, byte| value << 7 | u64::from(byte & 0x7F)), length))
}

fn kind(codec: Codec, unit: &[u8]) -> u8 {
    if codec == Codec::Hevc { unit[0] >> 1 & 0x3F } else { unit[0] & 0x1F }
}

/// Tipos dos parâmetros que vão para o cabeçalho do MP4, na ordem.
fn parameter_kinds(codec: Codec) -> &'static [u8] {
    match codec {
        Codec::H264 => &[7, 8],
        Codec::Hevc => &[32, 33, 34],
        Codec::Av1 => &[AV1_SEQUENCE],
    }
}

fn delimiter(codec: Codec) -> u8 {
    match codec {
        Codec::H264 => 9,
        Codec::Hevc => 35,
        Codec::Av1 => AV1_DELIMITER,
    }
}

/// Só os parâmetros de um pacote, do jeito que o `CodecConfig` guarda. Vazio se o pacote não traz todos.
pub fn parameter_sets(codec: Codec, stream: &[u8]) -> Vec<u8> {
    let wanted = parameter_kinds(codec);
    let found: Option<Vec<Vec<u8>>> = if codec == Codec::Av1 {
        let boxes = boxes(stream).unwrap_or_default();
        wanted.iter().map(|wanted| boxes.iter().find(|(kind, _)| kind == wanted).map(|(_, whole)| whole.to_vec())).collect()
    } else {
        let units = units(stream);
        let first = |wanted: &u8| units.iter().find(|unit| kind(codec, unit) == *wanted).map(|unit| [&START_CODE, *unit].concat());
        wanted.iter().map(first).collect()
    };
    found.unwrap_or_default().concat()
}

/// O pacote de um quadro como o MP4 guarda: no H.264 e no HEVC, tamanho no lugar do código de início e sem os parâmetros.
/// No AV1 o cabeçalho de sequência fica, porque a norma o exige em todo quadro-chave.
pub(crate) fn sample(codec: Codec, stream: &[u8]) -> Result<Vec<u8>, Error> {
    let mut sample = Vec::with_capacity(stream.len() + 16);
    if codec == Codec::Av1 {
        let kept = boxes(stream)?.into_iter().filter(|(kind, _)| ![AV1_DELIMITER, AV1_PADDING].contains(kind));
        kept.for_each(|(_, whole)| sample.extend(whole));
        return Ok(sample);
    }
    for unit in units(stream) {
        let kind = kind(codec, unit);
        if kind != delimiter(codec) && !parameter_kinds(codec).contains(&kind) {
            sample.extend((unit.len() as u32).to_be_bytes());
            sample.extend(unit);
        }
    }
    Ok(sample)
}

/// Separa um fluxo inteiro em quadros. Cada quadro precisa começar pelo delimitador do codec.
pub(crate) fn pictures(codec: Codec, stream: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    let mut add = |starts: bool, bytes: &[&[u8]]| {
        if starts {
            pictures.push(Vec::new());
        }
        if let Some(last) = pictures.last_mut() {
            bytes.iter().for_each(|bytes| last.extend(*bytes));
        }
    };
    if codec == Codec::Av1 {
        boxes(stream)?.into_iter().for_each(|(kind, whole)| add(kind == delimiter(codec), &[whole]));
    } else {
        units(stream).into_iter().for_each(|unit| add(kind(codec, unit) == delimiter(codec), &[&START_CODE, unit]));
    }
    Ok(pictures)
}

/// O quadro decodifica sozinho.
pub(crate) fn is_key(codec: Codec, picture: &[u8]) -> bool {
    match codec {
        Codec::H264 => units(picture).iter().any(|unit| kind(codec, unit) == 5),
        Codec::Hevc => units(picture).iter().any(|unit| (16..24).contains(&kind(codec, unit))),
        Codec::Av1 => !parameter_sets(codec, picture).is_empty(),
    }
}

pub(super) fn video_entry(config: &CodecConfig) -> Result<SampleEntry, Error> {
    let side = |pixels: u32| u16::try_from(pixels).map_err(|_| Error::Encoder(format!("{pixels} pixels não cabem no MP4")));
    let visual = Visual { data_reference_index: 1, width: side(config.width)?, height: side(config.height)?, ..Default::default() };
    if config.codec == Codec::Av1 {
        return Ok(Av01 { visual, av1c: av1c(&config.parameter_sets)?, ..Default::default() }.into());
    }
    let units = units(&config.parameter_sets);
    if !units.iter().map(|unit| kind(config.codec, unit)).eq(parameter_kinds(config.codec).iter().copied()) {
        return Err(Error::Encoder("o codificador não informou os parâmetros do vídeo".into()));
    }
    if config.codec == Codec::Hevc {
        return Ok(Hvc1 { visual, hvcc: hvcc(&units)?, ..Default::default() }.into());
    }
    let avcc = Avcc::new(units[0], units[1]).map_err(invalid)?;
    Ok(Avc1 { visual, avcc, btrt: None, colr: Vec::new(), pasp: None, taic: None, fiel: None, spatial: None }.into())
}

/// Perfil e nível saem do SPS: dois bytes de cabeçalho, um das camadas e doze de `profile_tier_level`.
///
/// ponytail: só o perfil Main, que é sempre 8 bits em 4:2:0, o que a v1 grava. Outro perfil pede ler o resto do SPS.
fn hvcc(units: &[&[u8]]) -> Result<Hvcc, Error> {
    let sequence = without_escapes(units[1]);
    let &[_, _, layers, profile, c0, c1, c2, c3, f0, f1, f2, f3, f4, f5, level, ..] = &sequence[..] else {
        return Err(Error::Encoder("SPS do HEVC cortado".into()));
    };
    if profile & 0b11111 != 1 {
        return Err(Error::Encoder(format!("perfil {} do HEVC não é gravado, só o Main", profile & 0b11111)));
    }
    let array = |unit: &&[u8]| HvcCArray { completeness: true, nal_unit_type: kind(Codec::Hevc, unit), nalus: vec![unit.to_vec()] };
    Ok(Hvcc {
        general_profile_space: profile >> 6,
        general_tier_flag: profile & 0b10_0000 != 0,
        general_profile_idc: profile & 0b1_1111,
        general_profile_compatibility_flags: [c0, c1, c2, c3],
        general_constraint_indicator_flags: [f0, f1, f2, f3, f4, f5],
        general_level_idc: level,
        chroma_format_idc: 1,
        num_temporal_layers: (layers >> 1 & 0b111) + 1,
        temporal_id_nested: layers & 1 != 0,
        length_size_minus_one: 3,
        arrays: units.iter().map(array).collect(),
        ..Hvcc::new()
    })
}

/// Tira o 3 que o codificador põe depois de dois zeros para nada parecer código de início.
fn without_escapes(unit: &[u8]) -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &byte in unit {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        bytes.push(byte);
    }
    bytes
}

/// Nível e camada do primeiro ponto de operação do cabeçalho de sequência.
///
/// ponytail: supõe 8 bits em 4:2:0, o que a v1 grava. Dez bits pedem ler o `color_config`, no fim do cabeçalho.
fn av1c(sequence: &[u8]) -> Result<Av1c, Error> {
    let broken = || Error::Encoder("o codificador não informou o cabeçalho de sequência do AV1".into());
    let (_, whole) = boxes(sequence)?.into_iter().find(|(kind, _)| *kind == AV1_SEQUENCE).ok_or_else(broken)?;
    let mut start = if whole[0] & 0b100 == 0 { 1 } else { 2 };
    if whole[0] & 0b10 != 0 {
        start += leb128(&whole[start..]).ok_or_else(broken)?.1;
    }
    let mut bits = BitReader { bytes: &whole[start..], at: 0 };
    let (level, tier) = bits.operating_point().ok_or_else(broken)?;
    if whole[start] >> 5 != 0 {
        return Err(Error::Encoder("só o perfil Main do AV1 é gravado".into()));
    }
    Ok(Av1c {
        seq_level_idx_0: level as u8,
        seq_tier_0: tier,
        chroma_subsampling_x: true,
        chroma_subsampling_y: true,
        config_obus: whole.to_vec(),
        ..Default::default()
    })
}

struct BitReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl BitReader<'_> {
    fn read(&mut self, count: usize) -> Option<u32> {
        let mut value = 0;
        for at in self.at..self.at + count {
            value = value << 1 | u32::from(self.bytes.get(at / 8)? >> (7 - at % 8) & 1);
        }
        self.at += count;
        Some(value)
    }

    fn flag(&mut self) -> Option<bool> {
        self.read(1).map(|bit| bit == 1)
    }

    /// `sequence_header_obu` da norma, do começo até o nível e a camada.
    fn operating_point(&mut self) -> Option<(u32, bool)> {
        self.read(4)?; // perfil e imagem parada
        if self.flag()? {
            return Some((self.read(5)?, false));
        }
        if self.flag()? {
            self.read(32)?;
            self.read(32)?;
            if self.flag()? {
                let zeros = std::iter::from_fn(|| self.flag()).take_while(|bit| !bit).count();
                self.read(zeros.min(32))?;
            }
            if self.flag()? {
                self.read(5 + 32 + 5 + 5)?;
            }
        }
        self.read(1 + 5 + 12)?; // atraso inicial, quantidade de pontos e o primeiro deles
        let level = self.read(5)?;
        Some((level, level > 7 && self.flag()?))
    }
}

pub(super) fn sound_entry(codec: &AudioCodec) -> SampleEntry {
    let audio = Audio { data_reference_index: 1, channel_count: 2, sample_size: 16, sample_rate: (audio::RATE as u16).into() };
    let AudioCodec::Aac(config) = codec else {
        return Ipcm { audio, pcmc: Some(PcmC { big_endian: false, sample_size: 16 }), chnl: None, btrt: None }.into();
    };
    let dec_config = DecoderConfig {
        object_type_indication: 0x40, // som do MPEG-4
        stream_type: 5,
        dec_specific: Some(DecoderSpecific { raw: config.clone(), ..Default::default() }),
        ..Default::default()
    };
    let es_desc = EsDescriptor { dec_config, sl_config: SLConfig::default(), ..Default::default() };
    Mp4a { audio, esds: Esds { es_desc }, btrt: None, taic: None }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: [u8; 24] = [0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 66, 0, 0, 1, 0x68, 7, 0, 0, 0, 1, 0x65, 5, 6];
    /// Delimitador, cabeçalho de sequência de 4 bytes, quadro de 3 bytes e enchimento.
    const AV1_STREAM: [u8; 15] = [0x12, 0, 0x0A, 4, 0, 0, 0x04, 0x40, 0x32, 2, 7, 8, 0x7A, 1, 0x80];

    #[test]
    fn a_sample_keeps_only_the_image_with_its_length() {
        assert_eq!(sample(Codec::H264, &STREAM).unwrap(), [0, 0, 0, 3, 0x65, 5, 6]);
    }

    #[test]
    fn parameter_sets_come_out_of_a_key_packet() {
        assert_eq!(parameter_sets(Codec::H264, &STREAM), [0, 0, 0, 1, 0x67, 66, 0, 0, 0, 1, 0x68, 7]);
        assert!(parameter_sets(Codec::H264, &[0, 0, 1, 0x65, 5]).is_empty());
        assert!(parameter_sets(Codec::H264, &[]).is_empty());
        assert!(parameter_sets(Codec::Hevc, &STREAM).is_empty());
    }

    #[test]
    fn an_av1_sample_loses_the_delimiter_and_the_padding() {
        assert_eq!(sample(Codec::Av1, &AV1_STREAM).unwrap(), AV1_STREAM[2..12]);
        assert_eq!(parameter_sets(Codec::Av1, &AV1_STREAM), AV1_STREAM[2..8]);
        assert_eq!(pictures(Codec::Av1, &AV1_STREAM.repeat(2)).unwrap(), [AV1_STREAM, AV1_STREAM]);
    }

    #[test]
    fn a_broken_stream_is_an_error_and_never_a_panic() {
        for cut in 0..AV1_STREAM.len() {
            let _ = sample(Codec::Av1, &AV1_STREAM[..cut]);
            let _ = av1c(&AV1_STREAM[..cut]);
        }
        assert!(sample(Codec::Av1, &AV1_STREAM[..11]).is_err());
        assert!(sample(Codec::Av1, &[0x32, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F]).is_err());
        assert!(av1c(&[]).is_err());
        let config = |codec, parameter_sets| CodecConfig { codec, width: 64, height: 48, parameter_sets };
        assert!(video_entry(&config(Codec::H264, Vec::new())).is_err());
        assert!(video_entry(&config(Codec::Hevc, [[0, 0, 1, 64], [0, 0, 1, 66], [0, 0, 1, 68]].concat())).is_err());
    }
}
