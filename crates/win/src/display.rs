//! Os monitores ligados, com o nome que a pessoa conhece e o caminho que não muda quando o Windows os renumera.

use std::mem;

use windows::Win32::{
    Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
        QueryDisplayConfig,
    },
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
};

use crate::device::text;

/// Entre perguntar quantos são e pedir a lista, um monitor pode ter entrado.
const TRIES: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    /// O caminho do aparelho. É o que se guarda.
    pub id: String,
    /// O modelo, como `AW2525HM`. Dois iguais ganham número.
    pub label: String,
    /// Nome que o Windows dá à saída, como `DISPLAY1`.
    pub name: String,
    /// O canto de cima à esquerda, em pixels. O do principal é zero.
    pub position: (i32, i32),
    pub size: (u32, u32),
}

impl Display {
    pub fn is_primary(&self) -> bool {
        self.position == (0, 0)
    }
}

/// O monitor com este caminho, se ele está ligado.
pub fn find(id: &str) -> Option<Display> {
    list().into_iter().find(|display| display.id == id)
}

/// Os ligados, com o principal na frente. Vazia no meio de uma troca.
pub fn list() -> Vec<Display> {
    let (paths, modes) = active();
    let mut displays: Vec<Display> = paths.iter().filter_map(|path| describe(path, &modes)).collect();
    displays.sort_by_key(|display| (!display.is_primary(), display.position));
    number(&mut displays);
    displays
}

fn active() -> (Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>) {
    for _ in 0..TRIES {
        let (mut paths, mut modes) = (0, 0);
        // SAFETY: as duas saídas são locais.
        if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) } != ERROR_SUCCESS {
            break;
        }
        let mut found =
            (vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize]);
        // SAFETY: as listas têm o tamanho declarado, e o Windows escreve no máximo isso.
        let read =
            unsafe { QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, found.0.as_mut_ptr(), &mut modes, found.1.as_mut_ptr(), None) };
        if read == ERROR_SUCCESS {
            found.0.truncate(paths as usize);
            found.1.truncate(modes as usize);
            return found;
        }
        if read != ERROR_INSUFFICIENT_BUFFER {
            tracing::warn!("QueryDisplayConfig: erro {}", read.0);
            break;
        }
    }
    Default::default()
}

fn describe(path: &DISPLAYCONFIG_PATH_INFO, modes: &[DISPLAYCONFIG_MODE_INFO]) -> Option<Display> {
    // SAFETY: sem o pedido de modos virtuais, o campo é sempre o índice.
    let mode = modes.get(unsafe { path.sourceInfo.Anonymous.modeInfoIdx } as usize)?;
    if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
        return None;
    }
    // SAFETY: o tipo diz que é este o campo escrito.
    let source = unsafe { mode.Anonymous.sourceMode };

    let mut output = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        },
        ..Default::default()
    };
    let mut device = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: path.targetInfo.adapterId,
            id: path.targetInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: o cabeçalho é o começo de cada estrutura e diz o tamanho dela inteira.
    let read =
        unsafe { DisplayConfigGetDeviceInfo((&raw mut output).cast()) == 0 && DisplayConfigGetDeviceInfo((&raw mut device).cast()) == 0 };
    let id = text(&device.monitorDevicePath);
    if !read || id.is_empty() {
        return None;
    }
    let name = text(&output.viewGdiDeviceName).trim_start_matches(r"\\.\").to_owned();
    let model = text(&device.monitorFriendlyDeviceName);
    // A tela de notebook costuma não dizer o modelo.
    let label = if model.trim().is_empty() { name.clone() } else { model.trim().to_owned() };
    Some(Display { id, label, name, position: (source.position.x, source.position.y), size: (source.width, source.height) })
}

/// Dois monitores do mesmo modelo não podem ter o mesmo nome na lista.
fn number(displays: &mut [Display]) {
    let labels: Vec<String> = displays.iter().map(|display| display.label.clone()).collect();
    for (index, display) in displays.iter_mut().enumerate() {
        if labels.iter().filter(|label| **label == labels[index]).count() > 1 {
            let place = labels[..=index].iter().filter(|label| **label == labels[index]).count();
            display.label = format!("{} ({place})", labels[index]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(label: &str, x: i32) -> Display {
        Display { id: format!("{label} {x}"), label: label.into(), name: "DISPLAY1".into(), position: (x, 0), size: (1920, 1080) }
    }

    #[test]
    fn only_twins_get_a_number() {
        let mut displays = [display("A", 0), display("B", 1920), display("A", 3840)];
        number(&mut displays);
        assert_eq!(displays.map(|display| display.label), ["A (1)", "B", "A (2)"]);
    }

    /// Sem monitor nenhum, como em servidor, a lista é vazia e não há o que conferir.
    #[test]
    fn the_list_agrees_with_the_main_monitor() {
        let displays = list();
        let Some(main) = displays.iter().find(|display| display.is_primary()) else { return };
        assert_eq!(crate::device::primary(), Some((main.name.clone(), main.size)));
        assert!(displays.iter().all(|display| find(&display.id).as_ref() == Some(display)));
        assert_eq!(find("um monitor que não existe"), None);
    }
}
