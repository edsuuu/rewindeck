//! Telas em `egui`. Conhece só o contrato: recebe um `Snapshot`, devolve pedidos ao motor e fala com o
//! aplicativo por [`Shell`].
#![forbid(unsafe_code)]

mod badges;
pub mod demo;
mod desk;
mod draft;
mod hotkey_entry;
mod icons;
mod kit;
mod monitors;
mod motion;
mod notices;
mod nvfbc_entry;
pub mod scene;
mod screen;
mod shell;
mod text;
pub mod theme;
mod toast;

pub use badges::{BADGE, Badge, badges, draw_badge};
pub use desk::{Desk, Section};
pub use hotkey_entry::combo;
pub use kit::take_clipped;
pub use notices::{NOTICE, NoticeLayout, Notices, notice_text};
pub use screen::{Page, Screen};
pub use shell::{
    Clip, DeskShell, Driver, DriverState, Entry, Export, Exporter, Folder, Fps, FpsSource, Installed, Journal, Library, Monitor, Outcome,
    Playback, Player, Release, STRIP_FRAMES, Severity, Shape, Shell, Startup, UpdateState, Updates, Video, VideoState,
};
pub use toast::{TOAST, Toast, ToastClick};
