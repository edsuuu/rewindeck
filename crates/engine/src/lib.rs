//! O gravador: tempo, arquivos e MP4. Não conhece Windows nem interface.
#![forbid(unsafe_code)]

pub mod capture;
pub mod disk;
pub mod excerpt;
pub mod mp4;
pub mod partial;
pub mod recording;
pub mod replay;
pub mod session;
pub mod sim;
pub mod sources;
mod take;
pub mod trim;
pub mod voice;
