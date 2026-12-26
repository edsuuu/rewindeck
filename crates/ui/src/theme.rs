//! Cores, letras e escala. Valores em `docs/arquitetura.md`.

use egui::{Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Vec2, ecolor::Rgba};

/// Tamanho para o qual as telas foram medidas.
pub const DESIGN: Vec2 = Vec2::new(1920.0, 1080.0);
/// Largura que as telas ocupam, com folga. Monitor mais estreito que isto encolhe tudo.
const NARROWEST: f32 = 1280.0;

pub const BAR: Color32 = Color32::from_black_alpha(230);
/// Bloco do menu.
pub const TILE: Color32 = Color32::from_black_alpha(217);
pub const SELECTED: Color32 = Color32::BLACK;
/// Fundo da janela do programa, e do menu ao lado dela.
pub const WINDOW: Color32 = Color32::from_rgb(0x19, 0x1B, 0x1E);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x0F, 0x10, 0x12);
pub const PANEL: Color32 = Color32::from_rgb(0x26, 0x2B, 0x2F);
pub const BUTTON: Color32 = Color32::from_rgb(0x32, 0x36, 0x3B);
pub const FIELD: Color32 = Color32::from_rgb(0x21, 0x23, 0x26);
pub const OUTLINE: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);
/// Opção escolhida ou interruptor que não pode mudar agora.
pub const OFF: Color32 = Color32::from_rgb(0x66, 0x66, 0x66);
pub const RAIL: Color32 = Color32::from_rgb(0xCC, 0xCC, 0xCC);
pub const TEXT: Color32 = Color32::WHITE;
/// Só sobre `BAR`, `SELECTED`, `PANEL` e `FIELD`.
pub const MUTED: Color32 = Color32::from_rgb(0x91, 0x91, 0x91);
pub const DISABLED: Color32 = Color32::from_rgb(0x88, 0x88, 0x88);
pub const WARN: Color32 = Color32::from_rgb(0xCC, 0x99, 0x33);
/// Só nos logs, para o erro não se confundir com o aviso.
pub const DANGER: Color32 = Color32::from_rgb(0xF0, 0x6A, 0x5C);
pub const SCRIM: Color32 = Color32::from_black_alpha(128);

/// O destaque é um só, e não se escolhe.
pub const ACCENT: Color32 = Color32::from_rgb(0x76, 0xB9, 0x00);
/// Texto sobre o destaque.
pub const ON_ACCENT: Color32 = Color32::WHITE;

/// Razão de contraste da WCAG 2.1 entre duas cores opacas.
pub fn contrast(one: Color32, other: Color32) -> f32 {
    let luminance = |color: Color32| {
        let color = Rgba::from(color);
        0.2126 * color.r() + 0.7152 * color.g() + 0.0722 * color.b()
    };
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub(crate) fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Letras e ajustes do `egui`. Chamar uma vez, antes do primeiro quadro.
pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::empty();
    let mut family = |family: FontFamily, sources: Vec<(&str, FontData)>| {
        let names = sources.iter().map(|(name, _)| (*name).to_owned()).collect();
        fonts.families.insert(family, names);
        fonts.font_data.extend(sources.into_iter().map(|(name, data)| (name.to_owned(), data.into())));
    };
    let plex = FontData::from_static(include_bytes!("../../../assets/fonts/IBMPlexSans-Regular.ttf"));
    let plex_bold = FontData::from_static(include_bytes!("../../../assets/fonts/IBMPlexSans-SemiBold.ttf"));
    let phosphor = FontData::from_static(include_bytes!("../../../assets/icons/Phosphor-Fill.ttf"));
    let with_system = |file: &str, name: &'static str, reserve: (&'static str, FontData)| {
        system_font(file).map(|data| (name, data)).into_iter().chain([reserve]).collect::<Vec<_>>()
    };
    let regular = with_system("segoeui.ttf", "segoe", ("plex", plex));
    family(FontFamily::Monospace, regular.clone());
    family(FontFamily::Proportional, regular);
    family(FontFamily::Name("bold".into()), with_system("segoeuib.ttf", "segoe-bold", ("plex-bold", plex_bold)));
    family(FontFamily::Name("icons".into()), vec![("phosphor", phosphor)]);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.global_style_mut(|style| {
        // Cada peça pinta o próprio estado desligado.
        style.visuals.disabled_alpha = 1.0;
        style.visuals.override_text_color = Some(TEXT);
        // A dica do mouse nasce com borda cinza e canto redondo, que nada aqui tem.
        style.visuals.window_fill = SELECTED;
        style.visuals.window_stroke = Stroke::NONE;
        style.visuals.menu_corner_radius = CornerRadius::ZERO;
        style.spacing.scroll.floating = false;
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.item_spacing = Vec2::ZERO;
    });
}

/// A Segoe UI é do Windows de quem usa: lida de lá, nunca distribuída.
#[cfg(windows)]
fn system_font(file: &str) -> Option<FontData> {
    let folder = std::env::var_os("WINDIR")?;
    let bytes = std::fs::read(std::path::Path::new(&folder).join("Fonts").join(file)).ok()?;
    Some(FontData::from_owned(bytes))
}

#[cfg(not(windows))]
fn system_font(_file: &str) -> Option<FontData> {
    None
}

/// Pixels por ponto de uma sobreposição deste tamanho, em pixels.
pub fn scale(window: egui::Vec2) -> f32 {
    (window.y / DESIGN.y).min(window.x / NARROWEST)
}

/// Escala da janela da sobreposição: pixels fixos para 1080 linhas, maiores ou menores conforme o monitor.
pub fn fit(ctx: &Context) {
    let window = ctx.content_rect().size();
    if window.min_elem() <= 0.0 {
        return;
    }
    let change = scale(window);
    if (change - 1.0).abs() > 0.001 {
        ctx.set_zoom_factor(ctx.zoom_factor() * change);
        ctx.request_discard("escala do monitor");
    }
}
