//! Números, durações e teclas nas duas línguas. As frases ficam ao lado de quem as mostra, sempre em par.

use rewindeck_core::{
    contract::{Method, SECOND, Tick},
    hotkeys::Combo,
    text::Language,
};

pub fn pick<'a>(language: Language, portuguese: &'a str, english: &'a str) -> &'a str {
    match language {
        Language::Portuguese => portuguese,
        Language::English => english,
    }
}

/// `1,9 GB`, com espaço que não quebra a linha, em unidades decimais, como o tamanho estimado.
pub fn bytes(language: Language, bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    if megabytes < 1000.0 {
        return format!("{megabytes:.0}\u{a0}MB");
    }
    let text = format!("{:.1}\u{a0}GB", megabytes / 1000.0);
    match language {
        Language::Portuguese => text.replace('.', ","),
        Language::English => text,
    }
}

/// `5 minutos e 15 segundos`.
pub fn duration(language: Language, seconds: u32) -> String {
    let count = |amount: u32, one: &str, many: &str| format!("{amount}\u{a0}{}", if amount == 1 { one } else { many });
    let minutes = count(seconds / 60, pick(language, "minuto", "minute"), pick(language, "minutos", "minutes"));
    let rest = count(seconds % 60, pick(language, "segundo", "second"), pick(language, "segundos", "seconds"));
    match (seconds / 60, seconds % 60) {
        (0, _) => rest,
        (_, 0) => minutes,
        _ => format!("{minutes} {} {rest}", pick(language, "e", "and")),
    }
}

/// `4:07`, ou `1:02:03` a partir de uma hora.
pub fn clock(tick: Tick) -> String {
    let seconds = tick.max(0) / SECOND;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// `4:07,25`, para acertar o corte no quadro.
pub fn precise(language: Language, tick: Tick) -> String {
    let hundredths = tick.max(0) / (SECOND / 100) % 100;
    format!("{}{}{hundredths:02}", clock(tick), pick(language, ",", "."))
}

/// `Alt+Shift+F10`.
pub fn combo(combo: &Combo) -> String {
    let key = combo.key.strip_prefix("Key").or_else(|| combo.key.strip_prefix("Digit")).unwrap_or(&combo.key);
    let modifiers = [(combo.control, "Ctrl+"), (combo.alt, "Alt+"), (combo.shift, "Shift+")];
    modifiers.into_iter().filter(|(held, _)| *held).map(|(_, name)| name).chain([key]).collect()
}

pub fn method(method: Method) -> &'static str {
    match method {
        Method::Wgc => "Windows Graphics Capture",
        Method::Dda => "Desktop Duplication",
        Method::NvFbc => "NVIDIA Framebuffer Capture",
    }
}
