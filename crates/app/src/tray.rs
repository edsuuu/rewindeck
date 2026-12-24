//! O ícone perto do relógio: abrir e sair.

use std::sync::Arc;

use rewindeck_core::text::Language;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::icon::AppIcon;

/// O Windows reduz para o tamanho da bandeja em cada escala de monitor.
const SIDE: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    Open,
    Quit,
}

/// O ícone some quando o valor devolvido é largado.
pub fn new(language: Language, click: impl Fn(Click) + Send + Sync + Clone + 'static) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let (open, quit) = match language {
        Language::Portuguese => ("Abrir o Rewindeck", "Sair"),
        Language::English => ("Open Rewindeck", "Quit"),
    };
    let (open, quit) = (MenuItem::new(open, true, None), MenuItem::new(quit, true, None));
    let menu = Menu::with_items(&[&open, &quit])?;
    let (open, choose) = (open.id().clone(), click.clone());
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| choose(if event.id == open { Click::Open } else { Click::Quit }))));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            click(Click::Open);
        }
    }));
    let icon = Icon::from_rgba(AppIcon::rgba(SIDE), SIDE, SIDE)?;
    Ok(TrayIconBuilder::new().with_tooltip("Rewindeck").with_icon(icon).with_menu(Box::new(menu)).with_menu_on_left_click(false).build()?)
}
