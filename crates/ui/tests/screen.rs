//! Percorre todas as telas em todos os estados, com o motor simulado.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::BTreeSet,
    sync::{Mutex, MutexGuard, PoisonError},
};

use egui::{Key, Modifiers, Rect, accesskit::Role, pos2, vec2};
use egui_kittest::{
    Harness, Node,
    kittest::{NodeT, Queryable, by},
};
use rewindeck_core::{
    black::Verdict,
    contract::{Config, Corner, Method, MethodChoice, NvFbcState, Reduction, Request, SECOND, Snapshot, VoiceFilter},
    hotkeys::Action,
    size::{Quality, Resolution},
    text::Language,
};
use rewindeck_ui::{
    BADGE, Badge, Desk, DriverState, Export, Page, Section, Shape, TOAST, Toast, ToastClick, UpdateState, Video, VideoState, badges,
    demo::{
        DemoLibrary, DemoShell, idle, installed, on_nvidia, release, running,
        stage::{Show, Stage, Stand, stages},
        videos,
    },
    take_clipped, theme,
};

/// O verde do destaque, como sai na imagem.
const ACCENT: [u8; 3] = [0x76, 0xB9, 0x00];

/// Um teste por vez desenha de verdade: no CI, em máquina recém-ligada, o driver por software do Windows às vezes cai quando dois
/// o usam juntos. A guarda vem antes do `Harness`, para sair depois dele.
fn painting() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

struct World {
    stand: Stand,
    requests: Vec<Request>,
}

impl World {
    /// O que o motor faria com o pedido, no que a tela percebe.
    fn answer(&mut self, request: Request) {
        let snapshot = &mut self.stand.stage.snapshot;
        match &request {
            Request::ReplayOn => snapshot.replay = Some(10 * SECOND),
            Request::ReplayOff => snapshot.replay = None,
            Request::StartRecording => snapshot.recording = Some(0),
            Request::StopRecording => snapshot.recording = None,
            Request::Mic(on) => snapshot.config.audio.microphone = *on,
            Request::Apply(config) => snapshot.config = (**config).clone(),
            Request::SwitchMethod(choice) => {
                snapshot.config.capture.choice = *choice;
                if let MethodChoice::Fixed(method) = choice {
                    snapshot.capture.method = Some(*method);
                }
            }
            _ => {}
        }
        self.requests.push(request);
    }

    /// Tudo que um clique pode mudar.
    fn fingerprint(&mut self) -> String {
        let playback = rewindeck_ui::Shell::player(&mut self.stand.stage.shell).playback();
        let Stand { screen, desk, stage, .. } = &self.stand;
        let DemoShell { log, exporter, driver, journal, startup, updates, .. } = &stage.shell;
        let window =
            format!("{desk:?} {:?} {} {:?} {} {startup:?} {updates:?}", exporter.state, exporter.clips.len(), driver.log, journal.opened);
        format!("{:?} {log:?} {playback:?} {screen:?} {window}", self.requests)
    }
}

fn harness(stage: Stage) -> Harness<'static, World> {
    let keys = stage.keys.clone();
    let world = World { stand: Stand::new(stage), requests: Vec::new() };
    let mut harness = Harness::builder().with_size(theme::DESIGN).with_context_setup(theme::install).build_ui_state(
        |ui, world: &mut World| {
            for request in world.stand.draw(ui) {
                world.answer(request);
            }
        },
        world,
    );
    harness.run_steps(3);
    for (modifiers, key) in keys {
        press(&mut harness, modifiers, key);
    }
    harness
}

fn page(page: Page, snapshot: Snapshot) -> Harness<'static, World> {
    harness(Stage::screen("teste", page, snapshot))
}

fn press(harness: &mut Harness<World>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(2);
}

fn key(harness: &mut Harness<World>, key: Key) {
    press(harness, Modifiers::NONE, key);
}

fn click(harness: &mut Harness<World>, name: &str) {
    control(harness, name).click();
    harness.run_steps(3);
}

const ROLES: [Role; 8] =
    [Role::Button, Role::Switch, Role::RadioButton, Role::CheckBox, Role::ComboBox, Role::ListBoxOption, Role::MenuItem, Role::Slider];

fn controls<'a>(harness: &'a Harness<World>) -> Vec<Node<'a>> {
    harness.root().query_all(by().predicate(|node| ROLES.contains(&node.role()))).collect()
}

fn name(node: &Node) -> String {
    format!("{:?} {}", node.accesskit_node().role(), node.accesskit_node().label().unwrap_or_default())
}

fn control<'a>(harness: &'a Harness<World>, name: &str) -> Node<'a> {
    let mut found = controls(harness).into_iter().filter(|node| node.accesskit_node().label().as_deref() == Some(name));
    found.next().unwrap_or_else(|| panic!("falta o controle {name}"))
}

fn focused(harness: &Harness<World>) -> Option<String> {
    controls(harness).iter().find(|node| node.is_focused()).map(name)
}

#[test]
fn the_native_window_waits_for_the_close_animation() {
    for reduced in [false, true] {
        let mut snapshot = idle();
        snapshot.config.look.reduce_motion = reduced;
        let mut harness = page(Page::Menu, snapshot);
        harness.state_mut().stand.screen.close();
        harness.run_steps(2);
        assert!(!harness.state().stand.screen.is_open());
        assert_eq!(harness.state().stand.screen.is_visible(), !reduced);
        harness.run_steps(40);
        assert!(!harness.state().stand.screen.is_visible());
    }
}

#[test]
fn opening_a_window_that_has_never_drawn_still_fades_in() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut screen = rewindeck_ui::Screen::default();
    screen.close();
    screen.open();
    let mut shell = rewindeck_ui::demo::DemoShell::default();
    let snapshot = idle();
    let input =
        egui::RawInput { time: Some(1.0), screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), theme::DESIGN)), ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| drop(screen.draw(ui, &snapshot, &mut shell)));
    output.textures_delta.clear();
    let painted = output.shapes.iter().any(|shape| shape.shape.visual_bounding_rect().is_positive());
    assert!(!painted, "o primeiro quadro da abertura deve começar transparente");
}

fn config<'a>(harness: &'a Harness<World>) -> &'a Config {
    &harness.state().stand.stage.snapshot.config
}

fn last<'a>(harness: &'a Harness<World>) -> Option<&'a Request> {
    harness.state().requests.last()
}

#[track_caller]
fn assert_rect(harness: &Harness<World>, name: &str, [x, y, width, height]: [f32; 4]) {
    let (found, expected) = (control(harness, name).rect(), Rect::from_min_size(pos2(x, y), vec2(width, height)));
    let error = (found.min - expected.min).abs().max((found.max - expected.max).abs()).max_elem();
    assert!(error <= 1.0, "{name}: {found:?}, esperado {expected:?}");
}

/// Critério 23, a 1920 × 1080.
#[test]
fn the_layout_matches_the_study() {
    let mut menu = page(Page::Menu, idle());
    assert_rect(&menu, "Contador de FPS", [440.0, 160.0, 240.0, 120.0]);
    assert_rect(&menu, "Diagnóstico", [440.0, 280.0, 240.0, 120.0]);
    assert_rect(&menu, "Replay", [720.0, 160.0, 240.0, 240.0]);
    assert_rect(&menu, "Gravar", [960.0, 160.0, 240.0, 240.0]);
    assert_rect(&menu, "Galeria", [1240.0, 160.0, 240.0, 120.0]);
    assert_rect(&menu, "Microfone", [1240.0, 300.0, 120.0, 100.0]);
    assert_rect(&menu, "Configurações", [1360.0, 300.0, 120.0, 100.0]);
    click(&mut menu, "Replay");
    assert_rect(&menu, "Ligar", [720.0, 400.0, 240.0, 44.0]);
    assert_rect(&menu, "Salvar", [720.0, 444.0, 240.0, 44.0]);

    let settings = page(Page::Settings, idle());
    assert_rect(&settings, "Indicadores na tela", [660.0, 248.0, 580.0, 64.0]);
    assert_rect(&settings, "Concluído", [1340.0, 160.0, 240.0, 80.0]);
    let recording = page(Page::Recording, idle());
    assert_rect(&recording, "Baixa", [660.0, 381.0, 150.0, 76.0]);
    assert_rect(&recording, "Personalizada", [1110.0, 381.0, 150.0, 76.0]);
}

/// A barra e as faixas não são controles: a prova delas é a cor dos pixels.
#[test]
fn bars_and_panels_are_painted_where_the_study_says() {
    let _painting = painting();
    let mut harness = Harness::builder().with_size(theme::DESIGN).with_context_setup(theme::install).wgpu().build_ui_state(
        |ui, world: &mut World| drop(world.stand.draw(ui)),
        World { stand: Stand::new(Stage::screen("teste", Page::Recording, idle())), requests: Vec::new() },
    );
    harness.run_steps(3);
    let image = harness.render().unwrap();
    let pixel = |x: u32, y: u32| image.get_pixel(x, y).0;
    let accent = |x, y| {
        let [red, green, blue, _] = pixel(x, y);
        [red, green, blue] == ACCENT
    };
    let dark = |x, y| pixel(x, y)[..3].iter().all(|channel| *channel < 24);
    assert!(dark(400, 78) && !dark(400, 200 + 300), "a barra tem 80 px");
    assert_ne!(pixel(300, 79), pixel(300, 81));
    let strip: Vec<u32> = (150..180).filter(|y| accent(800, *y)).collect();
    assert_eq!((strip.first(), strip.len()), (Some(&160), 6), "faixa do painel");
    let panel: Vec<u32> = (600..1320).filter(|x| accent(*x, 162)).collect();
    assert_eq!((panel.first(), panel.len()), (Some(&620), 680), "largura do painel");
}

/// Critério 24: nada de botão enfeite. Cada controle ligado muda alguma coisa, em toda tela e estado.
#[test]
fn every_control_has_a_name_and_an_effect() {
    let count = stages().len();
    let mut tried = 0;
    for index in 0..count {
        let fresh = || harness(stages().swap_remove(index));
        let probe = fresh();
        let stage = probe.state().stand.stage.name;
        for slot in 0..controls(&probe).len() {
            let mut harness = fresh();
            let nodes = controls(&harness);
            let node = &nodes[slot];
            let (label, role) = (name(node), node.accesskit_node().role());
            assert!(!node.accesskit_node().label().unwrap_or_default().is_empty(), "{stage}: controle sem nome");
            let chosen = matches!(role, Role::RadioButton | Role::ListBoxOption)
                && (node.accesskit_node().is_selected() == Some(true)
                    || node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True));
            // Esta linha espera a combinação: quem a muda é o teclado.
            let waiting = node.value().as_deref() == Some("Aperte…");
            if node.accesskit_node().is_disabled() || chosen || waiting {
                continue;
            }
            tried += 1;
            // A lista desenha uma linha além do que se vê: ali só o teclado chega.
            if matches!(role, Role::Slider | Role::ListBoxOption) {
                node.focus();
            } else {
                node.click();
            }
            drop(nodes);
            let before = harness.state_mut().fingerprint();
            harness.run_steps(3);
            if role == Role::ListBoxOption {
                key(&mut harness, Key::Enter);
            }
            if role == Role::Slider {
                key(&mut harness, Key::ArrowRight);
                if harness.state_mut().fingerprint() == before {
                    key(&mut harness, Key::ArrowLeft);
                }
            }
            assert_ne!(harness.state_mut().fingerprint(), before, "{stage}: {label} não faz nada");
        }
    }
    assert!(tried > 280, "só {tried} controles");
}

/// Critério 32: o Tab passa por todos os controles ligados e volta ao começo.
#[test]
fn tab_reaches_every_control() {
    for stage in stages() {
        // Na galeria de 500, o Tab anda pela lista inteira. Ela tem teste próprio.
        if stage.name == "galeria-500" || !matches!(stage.show, Show::Screen(_) | Show::Desk(_)) || stage.name.contains("repetido") {
            continue;
        }
        let stage_name = stage.name;
        let window = matches!(stage.show, Show::Desk(_));
        let mut harness = harness(stage);
        // Uma janela comum espera o primeiro Tab. A sobreposição já abre pronta para o teclado.
        assert!(window || focused(&harness).is_some(), "{stage_name}: a tela abre sem foco");
        let expected: BTreeSet<String> = controls(&harness).iter().filter(|node| !node.accesskit_node().is_disabled()).map(name).collect();
        let mut reached = BTreeSet::new();
        for _ in 0..expected.len() + 4 {
            key(&mut harness, Key::Tab);
            reached.extend(focused(&harness));
        }
        assert_eq!(reached, expected, "{stage_name}");
    }
}

#[test]
fn a_gallery_of_500_draws_few_rows_and_scrolls_with_the_keyboard() {
    let stage = stages().into_iter().find(|stage| stage.name == "galeria-500").unwrap();
    let mut harness = harness(stage);
    harness.get_by_label("500 vídeos");
    let rows =
        |harness: &Harness<World>| controls(harness).iter().filter(|node| node.accesskit_node().role() == Role::ListBoxOption).count();
    assert!(rows(&harness) < 12, "{} linhas", rows(&harness));
    control(&harness, "Replay 498").focus();
    harness.run_steps(2);
    for _ in 0..20 {
        key(&mut harness, Key::Tab);
    }
    assert_eq!(focused(&harness).as_deref(), Some("ListBoxOption Replay 478"));
    key(&mut harness, Key::Enter);
    harness.get_by_label_contains("0:42, ");
}

/// Português e inglês sem frase nossa cortada em nenhum estado.
#[test]
fn no_text_is_clipped() {
    for language in [Language::Portuguese, Language::English] {
        for mut stage in stages() {
            stage.snapshot.config.look.language = language;
            let name = stage.name;
            let harness = harness(stage);
            assert_eq!(take_clipped(&harness.ctx), Vec::<String>::new(), "{name} em {language:?}");
        }
    }
}

/// WCAG AA: 4,5 para texto. O contorno de foco usa as mesmas cores.
#[test]
fn colors_are_readable() {
    use theme::{BUTTON, FIELD, MUTED, PANEL, SELECTED, TEXT, WARN, contrast};
    // O aviso e o destaque também aparecem na linha escolhida da galeria, que é `BUTTON`.
    for back in [PANEL, SELECTED, FIELD, BUTTON] {
        for ink in [TEXT, WARN] {
            assert!(contrast(ink, back) >= 4.5, "{ink:?} em {back:?}: {}", contrast(ink, back));
        }
        assert!(contrast(theme::ACCENT, back) >= 4.5, "destaque em {back:?}");
    }
    for back in [PANEL, SELECTED, FIELD] {
        assert!(contrast(MUTED, back) >= 4.5, "{back:?}: {}", contrast(MUTED, back));
    }
}

/// Do primeiro uso ao replay salvo, sem mouse.
#[test]
fn the_keyboard_is_enough() {
    let mut harness = page(Page::Menu, Snapshot::default());
    assert_eq!(focused(&harness).as_deref(), Some("Button Replay"));
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Enter);
    assert_eq!(last(&harness), Some(&Request::ReplayOn));
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Tab);
    assert_eq!(focused(&harness).as_deref(), Some("MenuItem Salvar"));
    key(&mut harness, Key::Enter);
    assert_eq!(last(&harness), Some(&Request::SaveReplay));

    // Esc desfaz um passo de cada vez e devolve o foco a quem abriu.
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Escape);
    assert_eq!(focused(&harness).as_deref(), Some("Button Replay"));
    control(&harness, "Configurações").focus();
    harness.run_steps(2);
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Enter);
    assert_eq!(harness.state().stand.screen.page(), Page::Hotkeys);
    key(&mut harness, Key::Escape);
    assert_eq!(focused(&harness).as_deref(), Some("Button Atalhos do teclado"));
    key(&mut harness, Key::Escape);
    assert_eq!(focused(&harness).as_deref(), Some("Button Configurações"));
    key(&mut harness, Key::Escape);
    assert!(!harness.state().stand.screen.is_open());
    assert!(controls(&harness).is_empty());
}

/// Critério 25.
#[test]
fn recording_options_estimate_and_lock() {
    let mut harness = page(Page::Recording, idle());
    let duration = |harness: &Harness<World>| control(harness, "Duração do Replay").value().unwrap().replace('\u{a0}', " ");
    assert_eq!(duration(&harness), "5 minutos (1,9 GB)");
    control(&harness, "Duração do Replay").focus();
    harness.run_steps(2);
    key(&mut harness, Key::ArrowRight);
    assert_eq!(config(&harness).replay_seconds, 315);
    key(&mut harness, Key::End);
    assert_eq!((config(&harness).replay_seconds, duration(&harness).as_str()), (1800, "30 minutos (11,2 GB)"));
    key(&mut harness, Key::Home);
    assert_eq!(config(&harness).replay_seconds, 15);

    click(&mut harness, "Média");
    assert_eq!((config(&harness).quality, config(&harness).bitrate_mbps), (Quality::Medium, 25));
    control(&harness, "Taxa de bits").focus();
    harness.run_steps(2);
    key(&mut harness, Key::ArrowRight);
    assert_eq!((config(&harness).quality, config(&harness).bitrate_mbps), (Quality::Custom, 30));

    for (snapshot, reason) in [
        (Snapshot { replay: None, ..running(Verdict::Same) }, "Pare a gravação para mudar estas opções."),
        (Snapshot { recording: None, ..running(Verdict::Same) }, "Desligue o Replay para mudar estas opções."),
    ] {
        let locked = page(Page::Recording, snapshot);
        locked.get_by_label(reason);
        for node in controls(&locked) {
            let free = ["Fechar", "Voltar"].contains(&node.accesskit_node().label().unwrap_or_default().as_str());
            assert_eq!(node.accesskit_node().is_disabled(), !free, "{}", name(&node));
        }
    }
}

/// Critério 27.
#[test]
fn hotkeys_are_captured_checked_and_reset() {
    let mut harness = page(Page::Hotkeys, idle());
    let row = "Salvar o Replay";
    click(&mut harness, row);
    assert!(harness.state().stand.screen.is_capturing_hotkey());
    press(&mut harness, Modifiers::ALT, Key::F9);
    harness.get_by_label("Alt+F9 já serve para começar ou parar a gravação. Aperte outra combinação.");
    assert_eq!(harness.state().requests, []);
    // Uma tecla sozinha vale. A de escrever ganha um aviso.
    let warning = "Uma letra, um número ou o espaço sozinho deixa de funcionar nos jogos e no chat.";
    key(&mut harness, Key::End);
    assert_eq!(control(&harness, row).value().as_deref(), Some("End"));
    assert!(harness.query_by_label(warning).is_none());
    click(&mut harness, row);
    key(&mut harness, Key::K);
    assert_eq!(control(&harness, row).value().as_deref(), Some("K"));
    harness.get_by_label(warning);
    click(&mut harness, row);
    press(&mut harness, Modifiers::CTRL | Modifiers::SHIFT, Key::K);
    assert!(!harness.state().stand.screen.is_capturing_hotkey());
    assert_eq!(control(&harness, row).value().as_deref(), Some("Ctrl+Shift+K"));

    // Seta e Tab também são teclas; Esc desiste sem fechar a tela.
    click(&mut harness, row);
    press(&mut harness, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(config(&harness).hotkeys[&Action::SaveReplay].key, "ArrowUp");
    click(&mut harness, row);
    key(&mut harness, Key::Escape);
    assert_eq!(harness.state().stand.screen.page(), Page::Hotkeys);
    click(&mut harness, row);
    key(&mut harness, Key::Backspace);
    assert!(!config(&harness).hotkeys.contains_key(&Action::SaveReplay));
    let before = config(&harness).hotkeys.clone();
    click(&mut harness, "Redefinir para padrões");
    assert_eq!(config(&harness).hotkeys, before, "um clique só pergunta");
    click(&mut harness, "Redefinir mesmo?");
    assert_eq!(config(&harness).hotkeys, rewindeck_core::hotkeys::defaults());
}

/// Fechada, a tela não espera tecla nenhuma: os atalhos globais voltam a valer.
#[test]
fn closing_stops_the_hotkey_capture() {
    for close in
        [|harness: &mut Harness<World>| click(harness, "Fechar"), |harness: &mut Harness<World>| harness.state_mut().stand.screen.close()]
    {
        let mut harness = page(Page::Hotkeys, idle());
        click(&mut harness, "Salvar o Replay");
        assert!(harness.state().stand.screen.is_capturing_hotkey());
        close(&mut harness);
        assert!(!harness.state().stand.screen.is_open());
        assert!(!harness.state().stand.screen.is_capturing_hotkey());
        // Reaberta, começa sem espera.
        harness.state_mut().stand.screen.show(Page::Hotkeys);
        assert!(!harness.state().stand.screen.is_capturing_hotkey());
    }
}

/// Critério 28: o indicador nasce ligado e aparece sempre que algo grava.
#[test]
fn indicators_show_whenever_something_records() {
    let screen = Rect::from_min_size(pos2(0.0, 0.0), theme::DESIGN);
    assert_eq!(badges(screen, &Snapshot::default()), []);
    for snapshot in
        [Snapshot { replay: Some(0), ..Default::default() }, Snapshot { recording: Some(0), ..Default::default() }, running(Verdict::Same)]
    {
        assert_eq!(badges(screen, &snapshot), [(Badge::Status, Rect::from_min_size(pos2(1895.0, 5.0), BADGE))]);
    }
    let mut both = running(Verdict::Same);
    for corner in [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight] {
        both.config.indicators.status = Some(corner);
        both.config.indicators.fps = Some(corner);
        let shown = badges(screen, &both);
        assert!(shown.iter().all(|(_, rect)| screen.contains_rect(*rect)) && !shown[0].1.intersects(shown[1].1), "{corner:?}");
    }
    both.config.indicators = rewindeck_core::contract::Indicators { status: None, fps: None };
    assert_eq!(badges(screen, &both), []);
}

/// Critério 30: cortar, excluir com confirmação e não abrir o que ainda grava.
#[test]
fn the_gallery_trims_and_deletes() {
    let mut harness = page(Page::Gallery, idle());
    let source = videos()[1].path.clone();
    click(&mut harness, "Cortar");
    assert!(control(&harness, "Salvar corte").accesskit_node().is_disabled());
    for (handle, arrow, times) in [("Começo do corte", Key::ArrowRight, 5), ("Fim do corte", Key::ArrowLeft, 3)] {
        control(&harness, handle).focus();
        harness.run_steps(2);
        for _ in 0..times {
            key(&mut harness, arrow);
        }
    }
    harness.get_by_label("De 0:05 a 1:32: 1:27 no total");
    // Uma alça não passa pela outra.
    key(&mut harness, Key::Home);
    harness.get_by_label("De 0:05 a 0:06: 0:01 no total");
    key(&mut harness, Key::End);
    click(&mut harness, "Salvar corte");
    assert_eq!(last(&harness), Some(&Request::Trim { source: source.clone(), from: 5 * SECOND, to: 95 * SECOND }));

    click(&mut harness, "Excluir");
    assert_eq!(focused(&harness).as_deref(), Some("Button Manter"));
    key(&mut harness, Key::Escape);
    assert_eq!(focused(&harness).as_deref(), Some("Button Excluir"));
    assert_eq!(harness.state().stand.stage.shell.log, Vec::<String>::new());
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Enter);
    assert_eq!(harness.state().stand.stage.shell.log, [format!("delete {}", source.display())]);
    let DemoLibrary::Ready(left) = &harness.state().stand.stage.shell.library else { panic!("galeria sumiu") };
    assert!(left.iter().all(|video| video.path != source));

    click(&mut harness, &videos()[0].name());
    harness.get_by_label("Este vídeo ainda está sendo gravado");
    assert!(control(&harness, "Excluir").accesskit_node().is_disabled());
    assert!(controls(&harness).iter().all(|node| !name(node).ends_with(" Tocar")));
}

fn desk(section: Section, snapshot: Snapshot) -> Harness<'static, World> {
    harness(Stage::desk("teste", section, snapshot))
}

fn shell<'a>(harness: &'a mut Harness<World>) -> &'a mut DemoShell {
    &mut harness.state_mut().stand.stage.shell
}

/// Na menor janela e na de sempre, nenhum texto nosso fica de fora, nas duas línguas.
#[test]
fn the_desk_fits_its_smallest_window() {
    let languages = [Language::Portuguese, Language::English];
    for (language, size) in languages.into_iter().flat_map(|language| [(language, Desk::SMALLEST), (language, Desk::COMFORTABLE)]) {
        for mut stage in stages().into_iter().filter(|stage| matches!(stage.show, Show::Desk(_))) {
            stage.snapshot.config.look.language = language;
            let scrolls = matches!(stage.show, Show::Desk(Section::Settings(_)));
            let (shown, keys) = (stage.name, stage.keys.clone());
            let mut harness = Harness::builder().with_size(size).with_context_setup(theme::install).build_ui_state(
                |ui, world: &mut World| drop(world.stand.draw(ui)),
                World { stand: Stand::new(stage), requests: Vec::new() },
            );
            harness.run_steps(3);
            for (modifiers, key) in keys {
                press(&mut harness, modifiers, key);
            }
            assert_eq!(take_clipped(&harness.ctx), Vec::<String>::new(), "{shown}");
            let window = Rect::from_min_size(pos2(0.0, 0.0), size);
            for node in controls(&harness) {
                let card = node.accesskit_node().label().is_some_and(|label| videos().iter().any(|video| video.name() == label));
                // A folha dos ajustes rola para baixo, nunca para o lado.
                let mut window = window;
                if scrolls {
                    window.max.y *= 1.5;
                }
                assert!(card || window.contains_rect(node.rect()), "{shown}: {} em {:?}", name(&node), node.rect());
            }
        }
    }
}

#[test]
fn the_desk_cuts_a_clip() {
    let mut harness = desk(Section::Gallery, idle());
    let source = videos()[1].clone();
    click(&mut harness, &source.name());
    assert!(control(&harness, "Salvar clipe").accesskit_node().is_disabled(), "sem mudar nada, o clipe seria uma cópia");
    for (handle, arrow, times) in [("Começo do clipe", Key::PageUp, 2), ("Fim do clipe", Key::PageDown, 3)] {
        control(&harness, handle).focus();
        harness.run_steps(2);
        for _ in 0..times {
            key(&mut harness, arrow);
        }
    }
    click(&mut harness, "Com som");
    click(&mut harness, "Vertical 9:16");
    control(&harness, "Enquadramento").focus();
    harness.run_steps(2);
    key(&mut harness, Key::Home);
    click(&mut harness, "Salvar clipe");
    let clip = shell(&mut harness).exporter.clips.pop().expect("nenhum clipe pedido");
    assert_eq!((&clip.source, clip.sound, clip.shape, clip.focus), (&source.path, false, Shape::Vertical, 0.0));
    let step = 17 * 10 * SECOND / 1000;
    assert_eq!((clip.from, clip.to), (2 * step, 95 * SECOND - 3 * step));
    assert!(clip.cover.is_some());
    assert!(control(&harness, "Salvar clipe").accesskit_node().is_disabled(), "um por vez");
    click(&mut harness, "Cancelar");
    assert_eq!(shell(&mut harness).exporter.state, Export::Idle);

    // Pronto, dá para abrir o clipe dali mesmo.
    let made = videos()[3].clone();
    shell(&mut harness).exporter.state = Export::Done(made.path.clone());
    harness.run_steps(2);
    click(&mut harness, "Ver o clipe");
    harness.get_by_label(&made.name());
    assert!(control(&harness, "Salvar clipe").accesskit_node().is_disabled());
}

#[test]
fn the_ends_of_a_clip_never_cross_and_marks_follow_the_needle() {
    let mut harness = desk(Section::Gallery, idle());
    click(&mut harness, &videos()[1].name());
    let at = |harness: &Harness<World>, name: &str| control(harness, name).value().unwrap();
    control(&harness, "Fim do clipe").focus();
    harness.run_steps(2);
    key(&mut harness, Key::Home);
    assert_eq!(at(&harness, "Fim do clipe"), "0:00,20");
    key(&mut harness, Key::End);
    assert_eq!(at(&harness, "Fim do clipe"), "1:35,00");
    rewindeck_ui::Shell::player(shell(&mut harness)).seek(30 * SECOND);
    harness.run_steps(2);
    click(&mut harness, "Começar aqui");
    assert_eq!(at(&harness, "Começo do clipe"), "0:30,00");
    assert!(control(&harness, "Terminar aqui").accesskit_node().is_disabled(), "o clipe não teria duração");
    rewindeck_ui::Shell::player(shell(&mut harness)).seek(40 * SECOND);
    harness.run_steps(2);
    click(&mut harness, "Terminar aqui");
    harness.get_by_label("Duração: 0:10,00");

    // Tocar fora do trecho recomeça dele, e a prévia para no fim.
    click(&mut harness, "Tocar");
    let playback = rewindeck_ui::Shell::player(shell(&mut harness)).playback().unwrap();
    assert!(playback.playing && (30 * SECOND..35 * SECOND).contains(&playback.position), "{playback:?}");
    rewindeck_ui::Shell::player(shell(&mut harness)).seek(41 * SECOND);
    harness.run_steps(2);
    assert!(!rewindeck_ui::Shell::player(shell(&mut harness)).playback().unwrap().playing);
}

#[test]
fn the_desk_renames_deletes_and_searches() {
    let mut harness = desk(Section::Gallery, idle());
    let source = videos()[1].clone();
    click(&mut harness, &source.name());
    click(&mut harness, "Renomear");
    let folder = source.path.parent().unwrap().to_owned();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    harness.event(egui::Event::Text("Melhor jogada".into()));
    harness.run_steps(2);
    key(&mut harness, Key::Enter);
    harness.run_steps(3);
    assert_eq!(shell(&mut harness).log, [format!("rename {} Melhor jogada", source.path.display())]);
    harness.get_by_label("Melhor jogada");
    control(&harness, "Tocar");

    // A lixeira que recusa não fecha o vídeo.
    shell(&mut harness).failure = Some("A lixeira não aceitou.".into());
    click(&mut harness, "Excluir");
    assert_eq!(focused(&harness).as_deref(), Some("Button Manter"));
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Enter);
    harness.run_steps(3);
    harness.get_by_label("A lixeira não aceitou.");
    control(&harness, "Tocar");
    shell(&mut harness).failure = None;
    click(&mut harness, "Excluir");
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Enter);
    harness.run_steps(3);
    assert_eq!(shell(&mut harness).log.last().unwrap(), &format!("delete {}", folder.join("Melhor jogada.mp4").display()));
    assert!(harness.query_by_label("Tocar").is_none(), "volta para a grade");

    harness.get_by_label("Procurar pelo nome").focus();
    harness.run_steps(2);
    harness.event(egui::Event::Text("AMANHECER".into()));
    harness.run_steps(3);
    let cards = |harness: &Harness<World>| {
        let known: Vec<_> = videos().iter().map(Video::name).collect();
        controls(harness).iter().filter(|node| known.contains(&node.accesskit_node().label().unwrap_or_default())).count()
    };
    assert_eq!(cards(&harness), 1);
    harness.event(egui::Event::Text("zzz".into()));
    harness.run_steps(3);
    harness.get_by_label("Nada com esse nome");
}

/// Sair da galeria solta o arquivo, e sair dos atalhos devolve as teclas.
#[test]
fn leaving_a_section_lets_go_of_what_it_held() {
    let mut harness = desk(Section::Gallery, idle());
    click(&mut harness, &videos()[1].name());
    assert!(rewindeck_ui::Shell::player(shell(&mut harness)).playback().is_some());
    click(&mut harness, "Atalhos");
    assert!(rewindeck_ui::Shell::player(shell(&mut harness)).playback().is_none());
    click(&mut harness, "Salvar o Replay");
    assert!(harness.state().stand.desk.is_capturing_hotkey());
    press(&mut harness, Modifiers::CTRL | Modifiers::SHIFT, Key::K);
    assert_eq!(config(&harness).hotkeys[&Action::SaveReplay].key, "KeyK");
    click(&mut harness, "Salvar o Replay");
    click(&mut harness, "Driver NVIDIA");
    assert!(!harness.state().stand.desk.is_capturing_hotkey());
}

/// As páginas da janela mudam o mesmo `Config` da sobreposição.
#[test]
fn the_desk_changes_the_settings() {
    let open = |page, snapshot| desk(Section::Settings(page), snapshot);
    let mut harness = open(Page::Recording, idle());
    click(&mut harness, "1440p");
    click(&mut harness, "120");
    click(&mut harness, "Média");
    let now = config(&harness);
    assert_eq!((now.resolution, now.fps, now.quality, now.bitrate_mbps), (Resolution::Lines(1440), 120, Quality::Medium, 25));
    control(&harness, "Taxa de bits").focus();
    harness.run_steps(2);
    key(&mut harness, Key::ArrowRight);
    assert_eq!((config(&harness).quality, config(&harness).bitrate_mbps), (Quality::Custom, 30));

    let mut harness = open(Page::Monitor, idle());
    click(&mut harness, "Sala: 3840 × 2160");
    assert_eq!(config(&harness).monitor.as_ref().map(|monitor| monitor.name.as_str()), Some("Sala"));
    // Desligado, ele continua escolhido e continua na lista.
    shell(&mut harness).monitors.pop();
    harness.run_steps(2);
    control(&harness, "Sala: desligado");
    click(&mut harness, "Principal do Windows");
    assert_eq!(config(&harness).monitor, None);

    let mut harness = open(Page::Audio, idle());
    assert!(control(&harness, "Volume do microfone").accesskit_node().is_disabled());
    click(&mut harness, "Gravar o microfone");
    assert!(!control(&harness, "Volume do microfone").accesskit_node().is_disabled());
    click(&mut harness, "Separadas");
    assert!(config(&harness).audio.microphone && config(&harness).audio.separate_tracks);
    click(&mut harness, "Forte");
    click(&mut harness, "Cortar graves");
    assert!(control(&harness, "Limite para abrir").accesskit_node().is_disabled());
    click(&mut harness, "Silenciar entre as falas");
    control(&harness, "Limite para abrir").focus();
    harness.run_steps(2);
    key(&mut harness, Key::ArrowRight);
    let wanted = VoiceFilter { reduction: Reduction::Strong, low_cut: true, gate: true, gate_db: -44.0 };
    assert_eq!(config(&harness).audio.voice, wanted);

    let mut harness = open(Page::Indicators, idle());
    click(&mut harness, "FPS: Canto inferior direito");
    click(&mut harness, "Mostrar o estado");
    let shown = config(&harness).indicators.clone();
    assert_eq!((shown.status, shown.fps), (None, Some(Corner::BottomRight)));
    click(&mut harness, "Mostrar o estado");
    assert_eq!(config(&harness).indicators.status, Some(Corner::TopRight));

    let mut harness = open(Page::Diagnostics, running(Verdict::Same));
    click(&mut harness, "Desktop Duplication");
    assert_eq!(config(&harness).capture.choice, MethodChoice::Fixed(Method::Dda));
    click(&mut harness, "Automático");
    assert_eq!(config(&harness).capture.choice, MethodChoice::Auto);

    let mut harness = open(Page::Preferences, idle());
    click(&mut harness, "English");
    harness.get_by_label("Interface rendering");
}

/// O texto que vai para a área de transferência nos próximos quadros.
fn copied(harness: &mut Harness<World>) -> String {
    let copied = (0..3).find_map(|_| {
        harness.step();
        harness.output().platform_output.commands.iter().find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
    });
    copied.expect("nada foi copiado")
}

#[test]
fn one_line_of_the_log_is_copied_by_its_button_and_by_the_keyboard() {
    let mut harness = desk(Section::Logs, idle());
    let first = shell(&mut harness).journal.entries[1].text.lines().next().unwrap().to_owned();
    click(&mut harness, &first);
    control(&harness, "Copiar linha").click();
    let whole = copied(&mut harness);
    assert!(whole.starts_with("2026-12-24 18:02:07.129 ERROR rewindeck: a janela não abriu"), "{whole}");
    assert!(whole.ends_with("segunda linha do mesmo recado"), "o recado inteiro: {whole}");

    harness.event(egui::Event::Copy);
    assert_eq!(copied(&mut harness), whole);
}

#[test]
fn starting_with_windows_is_turned_off_and_on_in_the_preferences() {
    let mut harness = desk(Section::Settings(Page::Preferences), idle());
    for wanted in [false, true] {
        click(&mut harness, "Iniciar com o Windows");
        assert_eq!(shell(&mut harness).startup.0, Some(wanted));
    }
}

/// Ligar reinicia a placa: nada acontece sem a segunda confirmação.
#[test]
fn nvfbc_is_only_turned_on_after_a_question() {
    let off = || on_nvidia(NvFbcState::Off);
    for mut harness in [desk(Section::Settings(Page::Diagnostics), off()), page(Page::Diagnostics, off())] {
        click(&mut harness, "Ligar o NvFBC");
        assert!(shell(&mut harness).log.is_empty());
        click(&mut harness, "Cancelar");
        assert!(shell(&mut harness).log.is_empty());
        click(&mut harness, "Ligar o NvFBC");
        click(&mut harness, "Ligar agora");
        assert_eq!(shell(&mut harness).log, ["nvfbc on"]);
    }
    for state in [NvFbcState::Ready, NvFbcState::Blocked] {
        let harness = desk(Section::Settings(Page::Diagnostics), on_nvidia(state));
        assert!(harness.query_by_label("Ligar o NvFBC").is_none(), "{state:?}: não há o que ligar");
    }
}

#[test]
fn the_gallery_is_separated_by_game() {
    let mut harness = desk(Section::Gallery, idle());
    for name in ["Estrada Infinita", "Área de trabalho", "Sem jogo"] {
        harness.get_by_label(name);
    }
    harness.get_by_label("Procurar pelo nome").focus();
    harness.run_steps(2);
    harness.event(egui::Event::Text("estrada".into()));
    harness.run_steps(3);
    harness.get_by_label("Estrada Infinita");
    assert!(harness.query_by_label("Área de trabalho").is_none() && harness.query_by_label("Sem jogo").is_none());
}

#[test]
fn the_desk_filters_and_copies_the_logs() {
    let mut harness = desk(Section::Logs, idle());
    let entries = shell(&mut harness).journal.entries.clone();
    let lines = |harness: &Harness<World>| -> Vec<String> {
        let first = |text: &str| text.lines().next().unwrap().to_owned();
        let labels = controls(harness).into_iter().filter_map(|node| node.accesskit_node().label());
        labels.filter(|label| entries.iter().any(|entry| first(&entry.text) == *label)).collect()
    };
    let all = lines(&harness);
    assert_eq!(all.len(), entries.len());
    assert!(all[0].starts_with("Gravação salva"), "o mais novo primeiro: {all:?}");

    click(&mut harness, "Avisos e erros");
    assert_eq!(lines(&harness).len(), 2);
    control(&harness, "Copiar tudo").click();
    let copied = copied(&mut harness);
    assert!(copied.starts_with("2026-12-24 18:02:07.129 ERROR rewindeck: a janela não abriu"), "na ordem em que aconteceu: {copied}");
    assert!(copied.ends_with("WARN rewindeck_win::fps: a sessão de FPS não encerrou: erro 5"), "{copied}");

    click(&mut harness, "Só erros");
    assert_eq!(lines(&harness).len(), 1);
    click(&mut harness, "Abrir a pasta");
    assert_eq!(shell(&mut harness).journal.opened, 1);
}

#[test]
fn the_desk_says_its_version() {
    desk(Section::Gallery, idle()).get_by_label(concat!("v", env!("CARGO_PKG_VERSION")));
}

/// Em cima do número da versão. No meio de uma gravação ou de um clipe, atualizar perderia o vídeo.
#[test]
fn a_new_version_is_told_above_the_version_and_waits_for_the_videos() {
    let ready = |snapshot: Snapshot, export: Export| {
        let mut stage = Stage::desk("teste", Section::Gallery, snapshot);
        stage.shell.updates.state = UpdateState::Ready("0.10.12".into());
        stage.shell.exporter.state = export;
        harness(stage)
    };
    let mut harness = ready(idle(), Export::Idle);
    let version = harness.get_by_label(concat!("v", env!("CARGO_PKG_VERSION"))).rect();
    assert!(control(&harness, "Atualização nova v0.10.12").rect().bottom() <= version.top());
    click(&mut harness, "Atualização nova v0.10.12");
    assert_eq!(shell(&mut harness).updates.applied, 1);
    for mut harness in [ready(running(Verdict::Same), Export::Idle), ready(idle(), Export::Working(0.4))] {
        click(&mut harness, "Atualização nova v0.10.12");
        assert_eq!(shell(&mut harness).updates.applied, 0);
    }
}

/// Depois de se atualizar, o programa abre a seção em que a pessoa estava, e o vídeo.
#[test]
fn every_section_is_found_again_by_its_name() {
    let mut all = vec![Section::Gallery, Section::Driver, Section::Logs];
    all.extend(Page::ALL.map(Section::Settings).into_iter().filter(|section| Section::named(&section.name()).is_some()));
    assert_eq!(all.len(), 11);
    assert!(all.iter().all(|section| Section::named(&section.name()) == Some(*section)));
    assert_eq!(Section::named("Outra"), None);

    let mut harness = desk(Section::Logs, idle());
    let video = videos().into_iter().find(|video| video.state == VideoState::Ready).unwrap().path;
    harness.state_mut().stand.desk.show_video(video.clone());
    harness.run_steps(3);
    assert_eq!(harness.state().stand.desk.video(), Some(video.as_path()));
    assert!(rewindeck_ui::Shell::player(&mut harness.state_mut().stand.stage.shell).playback().is_some());
}

/// O que está travado se destrava na própria página.
#[test]
fn the_desk_unlocks_what_a_recording_holds() {
    let mut harness = desk(Section::Settings(Page::Recording), running(Verdict::Same));
    assert!(control(&harness, "Taxa de bits").accesskit_node().is_disabled());
    click(&mut harness, "Desligar o Replay");
    assert!(control(&harness, "Taxa de bits").accesskit_node().is_disabled(), "ainda grava");
    click(&mut harness, "Parar a gravação");
    assert_eq!(harness.state().requests, [Request::ReplayOff, Request::StopRecording]);
    assert!(!control(&harness, "Taxa de bits").accesskit_node().is_disabled());
    click(&mut harness, "Replay ligado");
    assert_eq!(harness.state().requests.last(), Some(&Request::ReplayOn));
}

#[test]
fn the_desk_changes_a_hotkey() {
    let mut harness = desk(Section::Settings(Page::Hotkeys), idle());
    let row = "Salvar o Replay";
    click(&mut harness, row);
    assert!(harness.state().stand.desk.is_capturing_hotkey());
    press(&mut harness, Modifiers::ALT, Key::F9);
    harness.get_by_label("Alt+F9 já serve para começar ou parar a gravação. Aperte outra combinação.");
    press(&mut harness, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(control(&harness, row).value().as_deref(), Some("Alt+ArrowUp"));
    click(&mut harness, row);
    key(&mut harness, Key::Escape);
    assert!(!harness.state().stand.desk.is_capturing_hotkey());
    assert_eq!(focused(&harness).as_deref(), Some("Button Salvar o Replay"));
    let before = config(&harness).hotkeys.clone();
    click(&mut harness, "Redefinir para padrões");
    assert_eq!(config(&harness).hotkeys, before, "um clique só pergunta");
    click(&mut harness, "Redefinir mesmo?");
    assert_eq!(config(&harness).hotkeys, rewindeck_core::hotkeys::defaults());
}

#[test]
fn the_driver_goes_from_check_to_install_and_waits_for_a_recording() {
    let mut harness = desk(Section::Driver, idle());
    click(&mut harness, "Procurar agora");
    shell(&mut harness).driver.state = DriverState::Available { installed: installed(), release: release() };
    harness.run_steps(2);
    click(&mut harness, "Baixar");
    harness.get_by_label("0\u{a0}MB de 1,0\u{a0}GB");
    shell(&mut harness).driver.state = DriverState::Ready { release: release() };
    harness.state_mut().stand.stage.snapshot.recording = Some(0);
    harness.run_steps(2);
    assert!(control(&harness, "Instalar").accesskit_node().is_disabled());
    harness.get_by_label("Pare a gravação para instalar o driver.");
    harness.state_mut().stand.stage.snapshot.recording = None;
    harness.run_steps(2);
    click(&mut harness, "Instalar");
    assert_eq!(shell(&mut harness).driver.log, ["check", "download", "install"]);
}

#[test]
fn the_toast_slides_opens_and_leaves() {
    let look = rewindeck_core::contract::Look::default();
    let run = |click: Option<&str>, until: f64| {
        let mut toast = Toast::default();
        toast.push("625.10".into());
        let look = look.clone();
        let mut harness = Harness::builder().with_size(TOAST).with_context_setup(theme::install).with_step_dt(0.1).build_ui_state(
            move |ui, (toast, clicks): &mut (Toast, Vec<ToastClick>)| {
                clicks.extend(toast.draw(ui, Rect::from_min_size(pos2(0.0, 0.0), TOAST), &look));
            },
            (toast, Vec::new()),
        );
        harness.run_steps(6);
        if let Some(name) = click {
            harness.get_by_label_contains(name).click();
        }
        harness.run_steps((until * 10.0) as usize);
        (harness.state().0.is_active(), harness.state().1.clone())
    };
    assert_eq!(run(None, 5.0), (true, vec![]));
    assert_eq!(run(None, 9.0), (false, vec![ToastClick::Close]));
    assert_eq!(run(Some("Driver 625.10 disponível"), 0.3), (false, vec![ToastClick::Open]));
    assert_eq!(run(Some("Fechar"), 0.3), (false, vec![ToastClick::Close]));
}

fn gallery_of(video: Video) -> Harness<'static, World> {
    let mut stage = Stage::screen("teste", Page::Gallery, idle());
    stage.shell.library = DemoLibrary::Ready(vec![video]);
    harness(stage)
}

#[track_caller]
fn assert_plays(harness: &mut Harness<World>) {
    assert!(harness.query_by_label("O tocador não abriu este vídeo").is_none());
    click(harness, "Tocar");
    control(harness, "Pausar");
}

/// O vídeo já escolhido abre sozinho quando a gravação termina, sem novo clique.
#[test]
fn the_chosen_video_opens_when_its_recording_ends() {
    let recording = videos().swap_remove(0);
    let ready = Video { state: VideoState::Ready, length: Some(95 * SECOND), ..recording.clone() };
    let mut harness = gallery_of(recording.clone());
    harness.get_by_label("Este vídeo ainda está sendo gravado");
    harness.state_mut().stand.stage.shell.library = DemoLibrary::Ready(vec![ready.clone()]);
    harness.run_steps(3);
    assert_plays(&mut harness);

    // Se o tocador recusar na hora, clicar no vídeo escolhido tenta de novo.
    let mut harness = gallery_of(recording);
    harness.state_mut().stand.stage.shell.player.failure = Some("O arquivo está em uso.".into());
    harness.state_mut().stand.stage.shell.library = DemoLibrary::Ready(vec![ready.clone()]);
    harness.run_steps(3);
    harness.get_by_label("O tocador não abriu este vídeo");
    harness.get_by_label("O arquivo está em uso.");
    harness.state_mut().stand.stage.shell.player.failure = None;
    click(&mut harness, &ready.name());
    assert_plays(&mut harness);
}

/// Lixeira que recusa: o vídeo segue tocável e a mensagem fala da exclusão, não do tocador.
#[test]
fn a_refused_delete_keeps_the_video_playable() {
    let mut harness = page(Page::Gallery, idle());
    let reason = "A lixeira não aceitou este arquivo.";
    harness.state_mut().stand.stage.shell.failure = Some(reason.into());
    click(&mut harness, "Excluir");
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Enter);
    harness.run_steps(2);
    assert_eq!(harness.state().stand.stage.shell.log.len(), 1);
    harness.get_by_label(reason);
    assert_eq!(focused(&harness).as_deref(), Some("Button Excluir"));
    assert_plays(&mut harness);
}

/// Critério 33: trocar aqui muda o método no motor, e o automático volta.
#[test]
fn diagnostics_switch_the_method() {
    let mut harness = page(Page::Diagnostics, running(Verdict::Hole));
    harness.get_by_label("O método em uso tem uma parte preta que o outro não tem.");
    harness.get_by_label("Windows Graphics Capture: Imagem da última comparação");
    harness.get_by_label("Desktop Duplication: Imagem da última comparação");
    click(&mut harness, "Trocar método");
    assert_eq!(last(&harness), Some(&Request::SwitchMethod(MethodChoice::Fixed(Method::Dda))));
    click(&mut harness, "Trocar método");
    assert_eq!(last(&harness), Some(&Request::SwitchMethod(MethodChoice::Fixed(Method::Wgc))));
    click(&mut harness, "Voltar ao automático");
    assert_eq!(last(&harness), Some(&Request::SwitchMethod(MethodChoice::Auto)));
    assert_eq!(harness.state().requests.len(), 3);
}

/// Critério 29: entrada em dois tempos, que "Reduzir movimento" pula.
#[test]
fn notices_enter_in_two_steps_unless_motion_is_reduced() {
    let _painting = painting();
    let render = |reduce_motion: bool, steps: usize| {
        let mut stage = stages().into_iter().find(|stage| stage.name == "avisos").unwrap();
        stage.snapshot.config.look.reduce_motion = reduce_motion;
        let mut harness =
            Harness::builder().with_size(theme::DESIGN).with_context_setup(theme::install).wgpu().with_step_dt(0.02).build_ui_state(
                |ui, world: &mut World| drop(world.stand.draw(ui)),
                World { stand: Stand::new(stage), requests: Vec::new() },
            );
        harness.run_steps(steps);
        let image = harness.render().unwrap();
        // O primeiro aviso fica em 180, 180 e mede 300 × 90. Meio e pé dele, com e sem texto.
        (180..270).flat_map(|y| (180..480).map(move |x| (x, y))).map(|(x, y)| image.get_pixel(x, y).0).collect::<Vec<_>>()
    };
    let foot = |image: &[[u8; 4]], color: [u8; 3]| image[85 * 300..86 * 300].iter().filter(|pixel| pixel[..3] == color).count();
    let black = |image: &[[u8; 4]]| foot(image, [0, 0, 0]);
    let accent = |image: &[[u8; 4]]| foot(image, ACCENT);
    let strip = render(false, 4);
    assert!(accent(&strip) > 200 && black(&strip) == 0, "primeiro só a faixa: {}", accent(&strip));
    let body = render(false, 20);
    assert!(black(&body) > 280 && accent(&body) == 5, "depois o fundo: {}", black(&body));
    let settled = render(false, 50);
    assert!(body != settled, "o texto entra por último");
    assert!(render(true, 0) == settled, "com menos movimento, o aviso já aparece inteiro");
}

#[test]
fn large_notices_flip_in_depth_with_readable_text_offscreen() {
    let _painting = painting();
    use rewindeck_core::contract::{Look, Notice};
    use rewindeck_ui::{NoticeLayout, Notices};

    let first = "A gravação encontrou uma falha no dispositivo durante o processamento dos quadros e precisa reiniciar o codificador";
    let next = "O dispositivo de captura voltou a funcionar e os próximos quadros podem ser processados normalmente pelo codificador";
    let mut notices = Notices::default();
    notices.push(Notice::Failed { reason: first.into() });
    let mut harness = Harness::builder().with_size(vec2(512.0, 300.0)).with_context_setup(theme::install).wgpu().build_ui_state(
        |ui, notices: &mut Notices| {
            ui.painter().rect_filled(ui.max_rect(), 0.0, egui::Color32::from_rgb(44, 50, 58));
            let look = Look::default();
            notices.prepare(ui, &look);
            notices.draw(ui, notices.layout().viewport(ui.max_rect()), &look);
        },
        notices,
    );
    harness.input_mut().time = Some(0.0);
    harness.step();
    harness.state_mut().push_flip(Notice::Failed { reason: next.into() });
    harness.input_mut().time = Some(4.9);
    harness.step();
    assert_eq!(harness.state().layout(), NoticeLayout::Tall);
    let message_fits = |harness: &Harness<Notices>, message: &str| {
        let text = harness
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == message => Some(text),
                _ => None,
            })
            .expect("o aviso deve ter seu texto desenhado");
        assert!(!text.galley.elided, "a mensagem de teste precisa caber inteira");
        let viewport = harness.state().layout().viewport(harness.ctx.content_rect());
        let body = harness.state().layout().body(viewport);
        assert!(body.shrink2(vec2(0.0, 4.0)).contains_rect(Rect::from_min_size(text.pos, text.galley.size())));
    };
    message_fits(&harness, &format!("Não deu certo: {first}"));
    let flat = harness.render().unwrap();
    harness.input_mut().time = Some(5.1);
    harness.step();
    harness.input_mut().time = Some(5.3);
    harness.step();
    harness.get_by_label(&format!("Não deu certo: {first}"));
    let tilted = harness.render().unwrap();
    // Retângulo preto encolhe e ganha perspectiva. Não é só uma troca de opacidade.
    let flat_black = flat.pixels().filter(|pixel| pixel.0 == [0, 0, 0, 255]).count();
    let tilted_black = tilted.pixels().filter(|pixel| pixel.0 == [0, 0, 0, 255]).count();
    assert!(flat_black > tilted_black + 1000, "pixels pretos: plano={flat_black}, giro={tilted_black}");
    let mut white = 0;
    for (before, during) in flat.pixels().zip(tilted.pixels()) {
        if before.0 == [255, 255, 255, 255] {
            white += 1;
            assert_eq!(during.0, before.0, "a contrarrotação mantém o texto no plano frontal");
        }
    }
    assert!(white > 100);
    harness.input_mut().time = Some(5.55);
    harness.step();
    harness.get_by_label(&format!("Não deu certo: {next}"));
    harness.input_mut().time = Some(6.151);
    harness.step();
    let settled = harness.render().unwrap();
    assert_eq!(harness.state().layout(), NoticeLayout::Tall);
    let settled_black = settled.pixels().filter(|pixel| pixel.0 == [0, 0, 0, 255]).count();
    assert!(settled_black > tilted_black + 1000);
    message_fits(&harness, &format!("Não deu certo: {next}"));
    let mut shots = vec![("01-tall-flat", flat), ("02-tall-flip", tilted), ("03-tall-after", settled)];
    for (start, notice, expected, name) in [
        (7.0, Notice::Failed { reason: "Falha na captura de vídeo durante a gravação".into() }, NoticeLayout::Large, "04-large"),
        (9.0, Notice::ReplayOn, NoticeLayout::Small, "05-small"),
    ] {
        *harness.state_mut() = Notices::default();
        harness.state_mut().push(notice);
        harness.input_mut().time = Some(start);
        harness.step();
        harness.input_mut().time = Some(start + 1.1);
        harness.step();
        assert_eq!(harness.state().layout(), expected);
        shots.push((name, harness.render().unwrap()));
    }
    if let Some(folder) = std::env::var_os("REWINDECK_NOTICE_ARTIFACTS") {
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        for (name, image) in shots {
            image.save(folder.join(format!("{name}.png"))).unwrap();
        }
    }
}
