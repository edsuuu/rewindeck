//! O que o `diagnose` mostra: vê os dois métodos no mesmo instante, compara e monta o relatório. Sem nada do Windows.

use rewindeck_core::{
    black::{GRID_SIZE, Grid, Limits, Verdict, compare},
    contract::{Error, Method, Probe, SECOND, Tick},
};
use rewindeck_engine::{
    capture::CaptureMethod,
    sources::{Clock, Frame},
};
use serde_json::{Value, json};

use crate::capture::method_name;

pub const METHODS: [Method; 2] = [Method::Wgc, Method::Dda];
/// Os primeiros quadros de uma captura podem vir incompletos.
const SETTLE: Tick = SECOND / 2;
const LIMIT: Tick = 2 * SECOND;

/// A imagem inteira e a reduzida do mesmo instante, ou o motivo de não haver.
pub type View = Result<(Frame, Probe), String>;
type Captures = [Result<Box<dyn CaptureMethod>, Error>; 2];

/// Espera até os dois métodos terem imagem, por no máximo dois segundos.
pub fn look(captures: Captures, clock: &dyn Clock) -> [View; 2] {
    let mut captures = captures.map(|capture| capture.map_err(|error| error.to_string()));
    let start = clock.now();
    loop {
        let now = clock.now();
        let views = captures.each_mut().map(|capture| {
            let capture = capture.as_mut().map_err(|error| error.clone())?;
            let image = |capture: &mut dyn CaptureMethod| {
                capture.poll(now)?;
                Ok(capture.frame()?.zip(capture.probe()?))
            };
            image(capture.as_mut()).map_err(|error: Error| error.to_string())
        });
        let is_waiting = now - start < SETTLE || views.iter().any(|view| matches!(view, Ok(None)));
        if !is_waiting || now - start >= LIMIT {
            return views.map(|view| view?.ok_or_else(|| "nenhuma imagem em 2 segundos".into()));
        }
        clock.sleep_until(now + SECOND / 10);
    }
}

/// Cada método é julgado como se fosse o que está em uso.
pub fn methods(views: &[View; 2], limits: &Limits) -> Value {
    let describe = |index: usize| {
        let name = method_name(METHODS[index]);
        let (frame, probe) = match &views[index] {
            Ok(view) => view,
            Err(error) => return json!({ "name": name, "error": error }),
        };
        let verdict = views[1 - index].as_ref().map_or(Verdict::NotChecked, |(_, other)| compare(probe, other, limits).verdict);
        let grid = Grid::new(&probe.bgra).0;
        let line = |cells: &[u8]| cells.iter().map(|luma| format!("{luma:3}")).collect::<Vec<_>>().join(" ");
        json!({
            "name": name,
            "width": frame.width,
            "height": frame.height,
            "protected": probe.protected,
            "black_cells": grid.iter().filter(|&&luma| luma <= limits.black_max).count(),
            "verdict": explain(verdict),
            "grid": grid.chunks(GRID_SIZE.0).map(line).collect::<Vec<_>>(),
        })
    };
    json!([describe(0), describe(1)])
}

fn explain(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::NotChecked => "sem comparação, porque o outro método não entregou imagem",
        Verdict::Same => "nenhum buraco preto que o outro método não tenha",
        Verdict::Hole => "tem um buraco preto onde o outro método mostra imagem",
        Verdict::AllBlack => "está toda preta, e a do outro método não",
        Verdict::Protected => "o Windows avisou que escondeu conteúdo protegido",
    }
}

pub fn text(report: &Value) -> String {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let word = |value: &Value| value.as_str().unwrap_or("?").to_owned();
    let yes = |value: &Value| if value == &Value::Bool(true) { "sim" } else { "não" };
    let mut lines = vec![format!("Windows: build {}", report["windows_build"])];
    for adapter in list(&report["adapters"]) {
        lines.push(format!("Placa: {}, NVENC: {}", word(&adapter["name"]), yes(&adapter["nvenc"])));
        for monitor in list(&adapter["monitors"]) {
            let primary = if monitor["primary"] == true { ", principal" } else { "" };
            lines.push(format!("  Monitor {}: {} × {}{primary}", word(&monitor["name"]), monitor["width"], monitor["height"]));
        }
    }
    lines.push(format!("Monitor capturado: {}", word(&report["monitor"])));
    lines.push(format!("Preto até {}, imagem a partir de {}", report["black_max"], report["lit_min"]));
    let windows = list(&report["protected_windows"]);
    if windows.is_empty() {
        lines.push("Janelas que pedem para não ser capturadas: nenhuma".into());
    }
    for window in windows {
        let effect = if window["invisible"] == true { "some da imagem" } else { "sai preta" };
        lines.push(format!("Janela que pede para não ser capturada: \"{}\", {effect}", word(&window["title"])));
    }
    for method in list(&report["methods"]) {
        lines.push(format!("\n{}", word(&method["name"])));
        if let Some(error) = method["error"].as_str() {
            lines.push(format!("  Erro: {error}"));
            continue;
        }
        lines.push(format!("  Imagem: {} × {}", method["width"], method["height"]));
        lines.push(format!("  Veredito: {}", word(&method["verdict"])));
        lines.push(format!("  Conteúdo protegido: {}", yes(&method["protected"])));
        lines.push(format!("  Células pretas: {} de {}", method["black_cells"], GRID_SIZE.0 * GRID_SIZE.1));
        lines.extend(list(&method["grid"]).iter().map(|line| format!("  {}", word(line))));
    }
    lines.join("\n") + "\n"
}

/// Tira de todo texto do relatório o que diz de quem é o computador. Os segredos vêm em pares: o que sai e o que entra.
pub fn redact(value: &mut Value, secrets: &[(String, &str)]) {
    match value {
        Value::String(text) => *text = secrets.iter().fold(text.clone(), |text, (secret, mask)| hide(&text, secret, mask)),
        Value::Array(items) => items.iter_mut().for_each(|item| redact(item, secrets)),
        Value::Object(fields) => fields.values_mut().for_each(|field| redact(field, secrets)),
        _ => {}
    }
}

/// Troca as aparições inteiras, com maiúsculas ou minúsculas: "Ana" sai de "ana.docx" e fica em "banana".
fn hide(text: &str, secret: &str, mask: &str) -> String {
    let end_of_match = |text: &str| {
        let mut left = text.chars();
        let is_equal = secret.chars().all(|wanted| left.next().is_some_and(|found| found.to_lowercase().eq(wanted.to_lowercase())));
        let is_whole = !left.clone().next().is_some_and(char::is_alphanumeric);
        (is_equal && is_whole && !secret.is_empty()).then(|| text.len() - left.as_str().len())
    };
    let (mut clean, mut rest) = (String::new(), text);
    let mut is_inside_word = false;
    while let Some(next) = rest.chars().next() {
        if !is_inside_word && let Some(end) = end_of_match(rest) {
            clean += mask;
            rest = &rest[end..];
            continue;
        }
        is_inside_word = next.is_alphanumeric();
        clean.push(next);
        rest = &rest[next.len_utf8()..];
    }
    clean
}

#[cfg(test)]
mod tests {
    use rewindeck_core::black::PROBE_SIZE;
    use rewindeck_engine::{sim::SimClock, sources::Image};

    use super::*;

    /// Um método que só tem imagem depois de um tempo, com uma faixa preta no alto.
    struct Late {
        ready_at: Tick,
        black_lines: usize,
        now: Tick,
    }

    impl CaptureMethod for Late {
        fn poll(&mut self, until: Tick) -> Result<bool, Error> {
            self.now = until;
            Ok(true)
        }

        fn frame(&mut self) -> Result<Option<Frame>, Error> {
            Ok((self.now >= self.ready_at).then(|| Frame { width: 2, height: 2, at: self.now, image: Image::Bgra([9; 16].into()) }))
        }

        fn probe(&mut self) -> Result<Option<Probe>, Error> {
            let mut bgra = vec![100; PROBE_SIZE.0 * PROBE_SIZE.1 * 4];
            bgra[..self.black_lines * PROBE_SIZE.0 * 4].fill(0);
            Ok(Some(Probe { bgra, protected: false }))
        }
    }

    fn late(ready_at: Tick, black_lines: usize) -> Result<Box<dyn CaptureMethod>, Error> {
        Ok(Box::new(Late { ready_at, black_lines, now: 0 }))
    }

    #[test]
    fn it_waits_for_both_methods_and_looks_at_the_same_instant() {
        let clock = SimClock::default();
        let views = look([late(0, 0), late(SECOND, 0)], &clock);
        let instants = views.map(|view| view.unwrap().0.at);
        assert_eq!(instants, [SECOND, SECOND]);
    }

    #[test]
    fn a_method_that_fails_or_stays_silent_does_not_hide_the_other() {
        let views = look([Err(Error::Capture("negado".into())), late(0, 0)], &SimClock::default());
        assert_eq!(views[0].as_ref().err().unwrap(), "captura: negado");
        assert_eq!(views[1].as_ref().ok().unwrap().0.at, SETTLE);

        let views = look([late(0, 0), late(Tick::MAX, 0)], &SimClock::default());
        assert!(views[0].is_ok());
        assert_eq!(views[1].as_ref().err().unwrap(), "nenhuma imagem em 2 segundos");
    }

    #[test]
    fn the_report_blames_only_the_method_with_the_hole() {
        let views = look([late(0, 10), late(0, 0)], &SimClock::default());
        let methods = methods(&views, &Limits::default());
        assert_eq!(methods[0]["verdict"], explain(Verdict::Hole));
        assert_eq!(methods[0]["black_cells"], 64);
        assert_eq!(methods[1]["verdict"], explain(Verdict::Same));
        assert_eq!(methods[1]["black_cells"], 0);
        assert_eq!(methods[0]["grid"].as_array().unwrap().len(), GRID_SIZE.1);
    }

    #[test]
    fn the_text_says_everything_and_nothing_about_the_owner() {
        let views = look([Err(Error::Capture(r"D:\Gente\ana\x falhou em MESA-01".into())), late(0, 0)], &SimClock::default());
        let mut report = json!({
            "windows_build": 26300,
            "adapters": [{ "name": "Placa X", "nvenc": true,
                           "monitors": [{ "name": "DISPLAY1", "width": 2560, "height": 1440, "primary": true }] }],
            "monitor": "DISPLAY1",
            "black_max": 2,
            "lit_min": 12,
            "protected_windows": [{ "title": "Banana da Ana", "invisible": false }],
            "methods": methods(&views, &Limits::default()),
        });
        let secrets =
            [(r"D:\Gente\Ana".into(), "~"), ("ana".into(), "(usuário)"), ("mesa-01".into(), "(computador)"), (String::new(), "?")];
        redact(&mut report, &secrets);
        let text = text(&report);
        for expected in [
            "Windows: build 26300",
            "Placa: Placa X, NVENC: sim",
            "Monitor DISPLAY1: 2560 × 1440, principal",
            "\"Banana da (usuário)\", sai preta",
            r"Erro: captura: ~\x falhou em (computador)",
            "Desktop Duplication",
            "Células pretas: 0 de 576",
        ] {
            assert!(text.contains(expected), "falta {expected} em:\n{text}");
        }
        assert!(!report.to_string().to_lowercase().contains("mesa-01"));
    }
}
