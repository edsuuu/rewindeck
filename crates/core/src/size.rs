use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Quality {
    Low,
    Medium,
    #[default]
    High,
    Custom,
}

/// Altura do vídeo. `Native` é a do monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Resolution {
    #[default]
    Native,
    Lines(u32),
}

impl Resolution {
    /// Tamanho do vídeo num monitor: a mesma proporção, lados pares e nunca maior que a tela.
    pub fn fit(self, (width, height): (u32, u32)) -> (u32, u32) {
        let lines = match self {
            Self::Lines(lines) if lines >= 2 => lines.min(height),
            _ => height,
        };
        let columns = u64::from(width) * u64::from(lines) / u64::from(height.max(1));
        (columns as u32 & !1, lines & !1)
    }
}

/// Marcas do controle de duração do replay, em segundos. A primeira e a última são os limites.
pub const REPLAY_MARKS: [u32; 7] = [15, 300, 600, 900, 1_200, 1_500, 1_800];
/// Passo do mesmo controle.
pub const REPLAY_STEP: u32 = 15;

/// Tamanho de um vídeo em bytes, sem contar o som.
pub fn estimate(seconds: u32, mbps: u32) -> u64 {
    u64::from(seconds) * u64::from(mbps) * 1_000_000 / 8
}

/// O mais que o replay ocupa em disco, com o trecho que ainda não venceu e o que está aberto.
pub fn replay_space(seconds: u32, mbps: u32) -> u64 {
    estimate(seconds + 9, mbps) + 1_000_000
}

/// Duração que veio de fora, posta nos limites do controle.
pub fn replay_length(seconds: u32) -> u32 {
    seconds.clamp(REPLAY_MARKS[0], REPLAY_MARKS[REPLAY_MARKS.len() - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_matches_the_numbers_of_the_study() {
        assert_eq!(estimate(5 * 60, 50), 1_875_000_000);
        assert_eq!(estimate(10 * 60, 50), 3_750_000_000);
        assert_eq!(estimate(30 * 60, 50), 11_250_000_000);
        assert_eq!(estimate(30 * 60, 130), 29_250_000_000);
    }

    #[test]
    fn the_video_keeps_the_shape_of_the_monitor() {
        let sizes = |resolution: Resolution| [(1920, 1080), (3440, 1440), (1366, 768), (1080, 1921)].map(|size| resolution.fit(size));
        assert_eq!(sizes(Resolution::Native), [(1920, 1080), (3440, 1440), (1366, 768), (1080, 1920)]);
        assert_eq!(sizes(Resolution::Lines(720)), [(1280, 720), (1720, 720), (1280, 720), (404, 720)]);
        assert_eq!(sizes(Resolution::Lines(2160)), sizes(Resolution::Native), "imagem não é ampliada");
        assert_eq!(sizes(Resolution::Lines(0)), sizes(Resolution::Native), "ajuste sem sentido vale como o do monitor");
    }

    #[test]
    fn the_replay_asks_for_nine_more_seconds_than_it_shows() {
        // 309 s a 130 Mbps, mais 1 MB: o teto do critério 9.
        assert_eq!(replay_space(300, 130), 5_022_250_000);
    }

    #[test]
    fn a_length_from_a_broken_config_comes_back_to_the_limits() {
        assert_eq!([0, 14, 15, 300, 1_800, 1_801, u32::MAX].map(replay_length), [15, 15, 15, 300, 1_800, 1_800, 1_800]);
    }
}
