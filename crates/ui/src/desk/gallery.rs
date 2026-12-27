//! A grade de vídeos, e o que se faz com um arquivo inteiro: abrir, renomear e excluir.

use std::path::{Path, PathBuf};

use egui::{Align2, Color32, Key, Rect, ScrollArea, UiBuilder, accesskit::Role, pos2, scroll_area::ScrollBarVisibility, vec2};
use rewindeck_core::text::Language;

use super::{
    editor::Editor,
    pieces::{self, Answer, Field, Question},
};
use crate::{
    icons,
    kit::{Kit, State, Weight},
    screen::{Textures, explain},
    shell::{DeskShell, Library, Video, VideoState},
    text,
    theme::{self, bold, regular},
};

const GAP: f32 = 16.0;
/// Menor cartão. A grade põe quantos couberem na largura.
const NARROWEST: f32 = 230.0;
/// Nome e detalhe, embaixo da imagem.
const CAPTION: f32 = 56.0;
const HEADER: f32 = 60.0;
/// O nome do jogo, em cima dos vídeos dele.
const HEADING: f32 = 40.0;

/// Os vídeos de um jogo, do mais novo para o mais velho.
struct Group<'a> {
    game: Option<&'a str>,
    files: Vec<&'a Video>,
}

impl<'a> Group<'a> {
    /// Primeiro o jogo com o vídeo mais novo. Os soltos na pasta ficam no fim. `search` vale para o nome do vídeo e o do jogo.
    fn sort(files: &'a [Video], search: &str) -> Vec<Self> {
        let wanted = search.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&wanted);
        let mut groups: Vec<Self> = Vec::new();
        for file in files.iter().filter(|file| has(&file.name()) || file.game.as_deref().is_some_and(has)) {
            let game = file.game.as_deref();
            match groups.iter_mut().find(|group| group.game == game) {
                Some(group) => group.files.push(file),
                None => groups.push(Self { game, files: vec![file] }),
            }
        }
        groups.sort_by_key(|group| group.game.is_none());
        groups
    }

    fn heading(&self, kit: &mut Kit, rect: Rect) {
        let name = self.game.unwrap_or(kit.t("Sem jogo", "No game"));
        let count = match self.files.len() {
            1 => kit.t("1 vídeo", "1 video").to_owned(),
            count => format!("{count} {}", kit.t("vídeos", "videos")),
        };
        let line = Rect::from_min_size(rect.min, vec2(rect.width(), 26.0));
        kit.elided(line.with_max_x(line.right() - 100.0), Align2::LEFT_CENTER, name, bold(18.0), theme::TEXT, 1);
        kit.say(line.with_max_x(line.right() - 100.0), name);
        kit.text(line.with_min_x(line.right() - 100.0), Align2::RIGHT_CENTER, &count, regular(14.0), theme::MUTED);
    }
}

#[derive(Debug)]
enum Asking {
    Delete,
    Rename { name: String, refusal: Option<String> },
}

#[derive(Debug, Default)]
pub(super) struct Gallery {
    search: String,
    opened: Option<Editor>,
    asking: Option<Asking>,
    failure: Option<String>,
    textures: Textures,
}

impl Gallery {
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    pub fn video(&self) -> Option<&Path> {
        self.opened.as_ref().map(Editor::path)
    }

    pub fn show(&mut self, video: PathBuf) {
        self.opened = Some(Editor::new(video));
    }

    pub fn leave(&mut self, shell: &mut dyn DeskShell) {
        self.asking = None;
        if self.opened.take().is_some() {
            shell.player().close();
            self.textures.forget_gallery();
        }
    }

    pub fn draw(&mut self, kit: &mut Kit, area: Rect, shell: &mut dyn DeskShell) {
        kit.page = "desk gallery";
        self.follow_library(shell);
        if kit.ui.input(|input| input.key_pressed(Key::Escape)) {
            if self.asking.take().is_none() {
                self.close(shell);
            }
            kit.ui.ctx().request_repaint();
        }
        kit.locked(self.asking.is_some(), |kit| {
            if self.opened.is_none() {
                self.grid(kit, area, shell);
                return;
            }
            let stage = Rect::from_min_max(area.min + vec2(0.0, HEADER), area.max);
            self.header(kit, area, shell);
            if let Some(editor) = &mut self.opened
                && let Some(clip) = editor.draw(kit, stage, shell, &mut self.textures)
            {
                self.open(clip, shell);
            }
        });
        self.question(kit, shell);
    }

    /// O arquivo aberto pode sumir da pasta, ou terminar de ser gravado.
    fn follow_library(&mut self, shell: &mut dyn DeskShell) {
        let Some(editor) = &mut self.opened else { return };
        let Library::Ready(videos) = shell.library() else { return };
        match videos.iter().find(|file| file.path == editor.path()).map(|file| file.state) {
            Some(state) => editor.follow(state, shell.player()),
            None => {
                self.asking = None;
                self.close(shell);
            }
        }
    }

    fn open(&mut self, path: PathBuf, shell: &mut dyn DeskShell) {
        self.failure = None;
        // Quem abre no tocador é `follow_library`, que sabe se o arquivo já está pronto.
        shell.player().close();
        self.opened = Some(Editor::new(path));
    }

    fn close(&mut self, shell: &mut dyn DeskShell) {
        if self.opened.take().is_some() {
            shell.player().close();
            self.failure = None;
        }
    }

    fn grid(&mut self, kit: &mut Kit, area: Rect, shell: &mut dyn DeskShell) {
        self.toolbar(kit, area, shell);
        let rows = Rect::from_min_max(area.min + vec2(0.0, HEADER), area.max);
        // Copiado para a grade não prender o `shell` enquanto um clique abre um arquivo.
        let files = match shell.library() {
            Library::Loading => return skeleton(kit, rows),
            Library::Failed(reason) => {
                let reason = reason.to_owned();
                explain(kit, rows, icons::WARNING, kit.t("Não deu para ler a pasta de vídeos", "Couldn't read the videos folder"), &reason);
                let button = Rect::from_center_size(rows.center() + vec2(0.0, 130.0), vec2(200.0, 48.0));
                if kit.button(button, "reload", kit.t("Tentar de novo", "Try again"), Weight::Main, 16.0).clicked() {
                    shell.reload();
                }
                return;
            }
            Library::Ready(videos) => videos.to_vec(),
        };
        let groups = Group::sort(&files, &self.search);
        if groups.is_empty() {
            return Self::nothing(kit, rows, files.is_empty());
        }
        // Sem jogo nenhum, um título só diria o óbvio.
        let titled = groups.iter().any(|group| group.game.is_some());
        let heading = if titled { HEADING } else { 0.0 };

        let columns = ((rows.width() + GAP) / (NARROWEST + GAP)).floor().max(1.0);
        // Folga à direita para a barra de rolagem.
        let width = ((rows.width() - 14.0 - GAP * (columns - 1.0)) / columns).floor();
        let picture = vec2(width, (width * 9.0 / 16.0).round());
        let pitch = picture.y + CAPTION + GAP;
        let columns = columns as usize;
        let height = |group: &Group| heading + pitch * group.files.len().div_ceil(columns) as f32;
        let mut clicked = None;
        let mut ui = kit.ui.new_child(UiBuilder::new().max_rect(rows).id_salt("grid"));
        ui.shrink_clip_rect(rows);
        ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded).show_viewport(
            &mut ui,
            |ui, viewport| {
                ui.set_height(groups.iter().map(height).sum::<f32>() - GAP);
                // Uma linha a mais de cada lado, para o Tab ter para onde ir.
                let near = (viewport.min.y - 2.0 * pitch)..(viewport.max.y + pitch);
                let corner = ui.max_rect().min;
                let (mut top, mut index) = (0.0, 0);
                for group in &groups {
                    if titled && near.contains(&top) {
                        group.heading(&mut kit.over(ui), Rect::from_min_size(corner + vec2(0.0, top), vec2(rows.width() - 14.0, HEADING)));
                    }
                    for (slot, file) in group.files.iter().enumerate() {
                        let place = vec2((width + GAP) * (slot % columns) as f32, top + heading + pitch * (slot / columns) as f32);
                        if near.contains(&place.y) {
                            let rect = Rect::from_min_size(corner + place, vec2(width, picture.y + CAPTION));
                            if self.card(&mut kit.over(ui), rect, index, file) {
                                clicked = Some(file.path.clone());
                            }
                        }
                        index += 1;
                    }
                    top += height(group);
                }
            },
        );
        if let Some(path) = clicked {
            self.open(path, shell);
            kit.ui.ctx().request_repaint();
        }
    }

    fn toolbar(&mut self, kit: &mut Kit, area: Rect, shell: &mut dyn DeskShell) {
        let at = |x: f32, width: f32| Rect::from_min_size(area.min + vec2(x, 0.0), vec2(width, 40.0));
        kit.text(at(0.0, 130.0), Align2::LEFT_CENTER, kit.t("Galeria", "Gallery"), bold(24.0), theme::TEXT);
        let folder = at(area.width() - 150.0, 150.0);
        if pieces::labelled(kit, folder, "folder", kit.t("Abrir a pasta", "Open folder"), icons::FOLDER).clicked() {
            self.failure = shell.open_videos_folder().err();
        }
        let field = Field {
            key: "search",
            name: kit.t("Procurar pelo nome", "Search by name"),
            hint: kit.t("Procurar pelo nome", "Search by name"),
            icon: Some(icons::SEARCH),
            limit: 120,
        };
        field.draw(kit, at(area.width() - 150.0 - GAP - 260.0, 260.0), &mut self.search);
        if let Some(reason) = &self.failure {
            let rect = Rect::from_min_size(area.min + vec2(140.0, 0.0), vec2((area.width() - 580.0).max(120.0), 40.0));
            pieces::message(kit, rect, false, reason);
        }
    }

    fn nothing(kit: &mut Kit, rows: Rect, empty: bool) {
        let (title, help) = if empty {
            (
                kit.t("Nenhum vídeo ainda", "No videos yet"),
                kit.t(
                    "As gravações e os replays salvos aparecem aqui, prontos para assistir e cortar.",
                    "Recordings and saved replays show up here, ready to watch and trim.",
                ),
            )
        } else {
            (
                kit.t("Nada com esse nome", "Nothing with that name"),
                kit.t("Apague a procura para ver tudo de novo.", "Clear the search to see everything again."),
            )
        };
        explain(kit, rows, icons::SLATE, title, help);
    }

    fn card(&mut self, kit: &mut Kit, rect: Rect, index: usize, file: &Video) -> bool {
        let name = file.name();
        let length = file.length.map(text::clock).unwrap_or_default();
        let (detail, ink) = match file.state {
            VideoState::Ready => (text::bytes(kit.language, file.bytes), theme::MUTED),
            VideoState::Recording => (kit.t("Gravando", "Recording").into(), theme::ACCENT),
            VideoState::Broken => (kit.t("Não abre", "Can't open").into(), theme::WARN),
        };
        let value = format!("{length} {detail}");
        let state = State { value: Some(value.trim()), ..Default::default() };
        let response = kit.control(&format!("file {index}"), &name, rect, Role::Button, state);
        let amount = crate::motion::hover(kit.ui, &response, "card-hover");
        kit.fill(rect, theme::PANEL.lerp_to_gamma(Color32::WHITE, amount * 0.06));
        let picture = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - CAPTION));
        kit.fill(picture, theme::FIELD);
        match self.textures.thumbnail(kit.ui.ctx(), file) {
            Some(texture) => {
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                kit.ui.painter().image(texture, picture, whole, Color32::WHITE);
            }
            None => {
                let icon = if file.state == VideoState::Broken { icons::WARNING } else { icons::VIDEO };
                kit.icon(picture.center(), icon, 40.0, theme::MUTED);
            }
        }
        if !length.is_empty() {
            let width = 12.0 + 6.5 * length.len() as f32;
            let tag = Rect::from_min_max(picture.max - vec2(width, 20.0), picture.max);
            kit.fill(tag, theme::BAR);
            kit.paint(tag, Align2::CENTER_CENTER, &length, regular(12.0), theme::TEXT);
        }
        let label =
            |y: f32, height: f32| Rect::from_min_size(pos2(rect.left() + 10.0, picture.bottom() + y), vec2(rect.width() - 20.0, height));
        kit.elided(label(7.0, 20.0), Align2::LEFT_CENTER, &file.title(), bold(14.0), theme::TEXT, 1);
        kit.paint(label(29.0, 18.0), Align2::LEFT_CENTER, &detail, regular(12.0), ink);
        kit.ring(&response);
        response.on_hover_text(name).clicked()
    }

    /// Voltar, o nome do arquivo e o que se faz com ele inteiro.
    fn header(&mut self, kit: &mut Kit, area: Rect, shell: &mut dyn DeskShell) {
        let Some(path) = self.opened.as_ref().map(|editor| editor.path().to_owned()) else { return };
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let at = |x: f32, width: f32| Rect::from_min_size(area.min + vec2(x, 0.0), vec2(width, 40.0));
        if pieces::labelled(kit, at(0.0, 110.0), "back", kit.t("Galeria", "Gallery"), icons::BACK).clicked() {
            return self.close(shell);
        }
        let recording = self.opened.as_ref().is_some_and(Editor::is_recording);
        kit.locked(recording, |kit| {
            let locked = kit.t("Ainda está sendo gravado", "Still being recorded");
            let rename = pieces::labelled(kit, at(area.width() - 248.0, 128.0), "rename", kit.t("Renomear", "Rename"), icons::PENCIL);
            if rename.clicked() {
                self.asking = Some(Asking::Rename { name: name.clone(), refusal: None });
                *kit.focus = Some("name".into());
            }
            rename.on_disabled_hover_text(locked);
            let delete = pieces::labelled(kit, at(area.width() - 108.0, 108.0), "delete", kit.t("Excluir", "Delete"), icons::TRASH);
            if delete.clicked() {
                self.asking = Some(Asking::Delete);
                *kit.focus = Some("keep".into());
            }
            delete.on_disabled_hover_text(locked);
        });
        let middle = at(126.0, area.width() - 126.0 - 264.0);
        match &self.failure {
            Some(reason) => pieces::message(kit, middle, false, reason),
            None => {
                kit.elided(middle, Align2::LEFT_CENTER, &name, bold(18.0), theme::TEXT, 1);
                kit.say(middle, &name);
            }
        }
    }

    fn question(&mut self, kit: &mut Kit, shell: &mut dyn DeskShell) {
        let Some(path) = self.opened.as_ref().map(|editor| editor.path().to_owned()) else {
            self.asking = None;
            return;
        };
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let keep = kit.t("Manter", "Keep");
        match &mut self.asking {
            None => {}
            Some(Asking::Delete) => {
                let title = kit.t("Mandar para a lixeira?", "Move to the recycle bin?");
                let question = Question { title, keep, confirm: kit.t("Excluir", "Delete"), color: theme::WARN };
                let answer = question.draw(kit, |kit, rect| {
                    kit.elided(rect, Align2::LEFT_TOP, &name, regular(16.0), theme::TEXT, 3);
                    kit.say(rect, &name);
                    false
                });
                match answer {
                    Answer::Waiting => return,
                    Answer::Keep => {}
                    Answer::Confirm => {
                        // Preso no tocador, o Windows não deixa apagar.
                        shell.player().close();
                        match shell.delete(&path) {
                            Ok(()) => self.close(shell),
                            Err(reason) => self.keep_open(reason),
                        }
                    }
                }
                self.asking = None;
            }
            Some(Asking::Rename { name: wanted, refusal }) => {
                let title = kit.t("Novo nome", "New name");
                let question = Question { title, keep, confirm: kit.t("Renomear", "Rename"), color: theme::ACCENT };
                let answer = question.draw(kit, |kit, rect| {
                    let field = Field { key: "name", name: title, hint: "", icon: None, limit: 120 };
                    let entered = field.draw(kit, Rect::from_min_size(rect.min, vec2(rect.width(), 42.0)), wanted);
                    if let Some(reason) = refusal {
                        pieces::message(kit, Rect::from_min_max(rect.min + vec2(0.0, 48.0), rect.max), false, reason);
                    }
                    entered
                });
                match answer {
                    Answer::Waiting => return,
                    Answer::Confirm if wanted.trim() != name => {
                        shell.player().close();
                        match shell.rename(&path, wanted.trim()) {
                            Ok(renamed) => self.open(renamed, shell),
                            Err(reason) => {
                                *refusal = Some(reason);
                                *kit.focus = Some("name".into());
                                // O tocador foi fechado para soltar o arquivo, que continua com o nome de antes.
                                if let Some(editor) = &mut self.opened {
                                    editor.reopen();
                                }
                                return;
                            }
                        }
                    }
                    _ => {}
                }
                self.asking = None;
            }
        }
        kit.ui.ctx().request_repaint();
    }

    fn keep_open(&mut self, reason: String) {
        self.failure = Some(reason);
        if let Some(editor) = &mut self.opened {
            editor.reopen();
        }
    }
}

fn skeleton(kit: &mut Kit, rows: Rect) {
    let message = match kit.language {
        Language::Portuguese => "Lendo a pasta de vídeos…",
        Language::English => "Reading the videos folder…",
    };
    for slot in 0..3u8 {
        let corner = rows.min + vec2((NARROWEST + GAP) * f32::from(slot), 0.0);
        kit.fill(Rect::from_min_size(corner, vec2(NARROWEST, 129.0 + CAPTION)), theme::PANEL);
    }
    kit.text(
        Rect::from_min_size(rows.min + vec2(0.0, 204.0), vec2(400.0, 24.0)),
        Align2::LEFT_CENTER,
        message,
        regular(16.0),
        theme::MUTED,
    );
}
