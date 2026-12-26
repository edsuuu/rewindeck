//! De que jogo é a imagem: o programa que está na frente, quando ele é um jogo.

use std::{
    ffi::c_void,
    fs,
    path::{Component, Path, PathBuf},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    },
    thread,
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, RECT},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::Threading::{
            GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow},
    },
    core::{HSTRING, Owned, PWSTR},
};

const LOOK_EVERY: Duration = Duration::from_millis(500);

/// Pastas em que cada subpasta é um jogo.
const LIBRARIES: [&[&str]; 9] = [
    &["Riot Games"],
    &["Epic Games"],
    &["XboxGames"],
    &["GOG Games"],
    &["GOG Galaxy", "Games"],
    &["Ubisoft Game Launcher", "games"],
    &["EA Games"],
    &["Origin Games"],
    &["Rockstar Games"],
];
/// O que as lojas guardam ao lado dos jogos.
const LAUNCHERS: [&str; 4] = ["Riot Client", "Launcher", "Social Club", "Epic Online Services"];
/// Programas que ocupam a tela inteira e não são jogos.
const ORDINARY: [&str; 28] = [
    "explorer",
    "applicationframehost",
    "shellexperiencehost",
    "searchhost",
    "startmenuexperiencehost",
    "lockapp",
    "chrome",
    "msedge",
    "firefox",
    "brave",
    "opera",
    "vivaldi",
    "vlc",
    "mpc-hc",
    "mpc-hc64",
    "mpv",
    "obs64",
    "powerpnt",
    "mstsc",
    "discord",
    "spotify",
    "code",
    "devenv",
    "windowsterminal",
    "vmware",
    "virtualboxvm",
    "steam",
    "steamwebhelper",
];

/// Lembra o último programa que esteve na frente e não é este: com a sobreposição aberta, quem está na frente somos nós.
pub struct GameWatch {
    window: Arc<AtomicIsize>,
    over: Arc<AtomicBool>,
}

impl GameWatch {
    pub fn start() -> Self {
        let watch = Self { window: Arc::default(), over: Arc::default() };
        let (window, over) = (watch.window.clone(), watch.over.clone());
        thread::spawn(move || {
            while !over.load(Ordering::Relaxed) {
                look(&window);
                thread::sleep(LOOK_EVERY);
            }
        });
        watch
    }

    /// `None`: a pessoa está na área de trabalho ou num programa comum.
    pub fn name(&self) -> Option<String> {
        look(&self.window);
        Program::of(HWND(self.window.load(Ordering::Relaxed) as *mut c_void))?.game()
    }
}

impl Drop for GameWatch {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
    }
}

fn look(last: &AtomicIsize) {
    let mut process = 0;
    // SAFETY: escreve num inteiro nosso. Janela nula devolve zero.
    let (window, ours) = unsafe {
        let window = GetForegroundWindow();
        GetWindowThreadProcessId(window, Some(&mut process));
        (window, GetCurrentProcessId())
    };
    if process != 0 && process != ours {
        last.store(window.0 as isize, Ordering::Relaxed);
    }
}

/// O dono de uma janela.
struct Program {
    path: PathBuf,
    title: String,
    /// A janela cobre o monitor inteiro, sem barra de tarefas nem título.
    fills_monitor: bool,
}

impl Program {
    fn of(window: HWND) -> Option<Self> {
        // SAFETY: só lê uma janela que pode até já ter fechado: aí a chamada falha.
        unsafe {
            if !IsWindow(Some(window)).as_bool() {
                return None;
            }
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            let mut title = [0; 256];
            let length = GetWindowTextW(window, &mut title);
            Some(Self {
                path: path_of(process)?,
                title: String::from_utf16_lossy(&title[..length.max(0) as usize]),
                fills_monitor: fills_monitor(window),
            })
        }
    }

    fn game(&self) -> Option<String> {
        self.steam_name().or_else(|| self.folder_name()).or_else(|| self.screen_name())
    }

    /// `…\steamapps\common\<pasta>\…`: o nome de verdade está no manifesto ao lado.
    fn steam_name(&self) -> Option<String> {
        let (common, folder) = self.child_of(&["steamapps", "common"])?;
        let manifests = fs::read_dir(common.parent()?).into_iter().flatten().flatten().map(|entry| entry.path());
        let named = manifests.filter(|path| path.extension().is_some_and(|extension| extension == "acf")).find_map(|path| {
            let text = fs::read_to_string(path).ok()?;
            let value = |key: &str| {
                text.lines().find_map(|line| {
                    let mut parts = line.split('"').skip(1).step_by(2);
                    (parts.next() == Some(key)).then(|| parts.next()).flatten()
                })
            };
            (value("installdir")?.eq_ignore_ascii_case(&folder)).then(|| value("name").map(str::to_owned)).flatten()
        });
        Some(named.unwrap_or(folder))
    }

    fn folder_name(&self) -> Option<String> {
        let (_, folder) = LIBRARIES.iter().find_map(|library| self.child_of(library))?;
        (!LAUNCHERS.iter().any(|launcher| launcher.eq_ignore_ascii_case(&folder))).then_some(folder)
    }

    /// Fora das lojas conhecidas, jogo é o que ocupa a tela inteira.
    fn screen_name(&self) -> Option<String> {
        let stem = self.path.file_stem()?.to_string_lossy().into_owned();
        if !self.fills_monitor || ORDINARY.iter().any(|name| name.eq_ignore_ascii_case(&stem)) {
            return None;
        }
        let product = product_name(&self.path).filter(|name| !name.trim().is_empty() && !name.contains("Windows"));
        let title = Some(self.title.clone()).filter(|title| !title.trim().is_empty());
        product.or(title).or(Some(stem))
    }

    /// A pasta que termina em `parents`, e a subpasta dela por onde passa o caminho do programa.
    fn child_of(&self, parents: &[&str]) -> Option<(PathBuf, String)> {
        let parts: Vec<Component> = self.path.parent()?.components().collect();
        let same = |part: &Component, name: &&str| part.as_os_str().eq_ignore_ascii_case(name);
        let at = parts.windows(parents.len()).position(|window| window.iter().zip(parents).all(|(part, name)| same(part, name)))?;
        let end = at + parents.len();
        let folder = parts.get(end)?.as_os_str().to_string_lossy().into_owned();
        Some((parts[..end].iter().collect(), folder))
    }
}

/// Só o caminho: não lê nem abre a memória do jogo, que um antitrapaça recusaria.
fn path_of(process: u32) -> Option<PathBuf> {
    let mut name = [0_u16; 1024];
    let mut length = name.len() as u32;
    // SAFETY: o texto cabe em `length`, e `Owned` fecha o HANDLE uma vez.
    unsafe {
        let process: Owned<HANDLE> = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?);
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut length).ok()?;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&name[..length as usize])))
}

fn fills_monitor(window: HWND) -> bool {
    let (mut rect, mut monitor) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
    // SAFETY: escreve em estruturas nossas, com o tamanho declarado.
    let read = unsafe {
        GetWindowRect(window, &mut rect).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool()
    };
    let screen = monitor.rcMonitor;
    // Maximizada, a janela deixa a barra de tarefas à vista.
    read && rect.left <= screen.left && rect.top <= screen.top && rect.right >= screen.right && rect.bottom >= screen.bottom
}

/// O nome que o fabricante gravou no programa.
fn product_name(program: &Path) -> Option<String> {
    let program = HSTRING::from(program);
    let query = |block: &[u32], name: &str| -> Option<(*const u16, usize)> {
        let (mut value, mut length) = (ptr::null_mut(), 0);
        // SAFETY: `value` aponta para dentro de `block`, que vive mais que o uso.
        let found = unsafe { VerQueryValueW(block.as_ptr().cast(), &HSTRING::from(name), &mut value, &mut length) };
        (found.as_bool() && !value.is_null() && length > 0).then_some((value.cast_const().cast(), length as usize))
    };
    // SAFETY: o bloco tem o tamanho que o Windows pediu, e os textos são lidos dentro dele.
    unsafe {
        let size = GetFileVersionInfoSizeW(&program, None);
        // Em `u32` para a tabela de idiomas ficar alinhada.
        let mut block = vec![0_u32; (size as usize).div_ceil(4)];
        if size == 0 || GetFileVersionInfoW(&program, None, size, block.as_mut_ptr().cast()).is_err() {
            return None;
        }
        let (table, length) = query(&block, r"\VarFileInfo\Translation")?;
        if length < 4 {
            return None;
        }
        let (language, page) = (*table, *table.add(1));
        let (text, length) = query(&block, &format!(r"\StringFileInfo\{language:04x}{page:04x}\ProductName"))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        Some(text.trim_end_matches('\0').to_owned())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn program(path: &Path, fills_monitor: bool) -> Program {
        Program { path: path.to_owned(), title: "Título da janela".into(), fills_monitor }
    }

    #[test]
    fn a_steam_game_has_the_name_of_its_manifest() {
        let root = std::env::temp_dir().join(format!("rewindeck-jogos-{}", std::process::id()));
        let apps = root.join("SteamLibrary/steamapps");
        fs::create_dir_all(apps.join("common")).unwrap();
        let manifest =
            "\"AppState\"\n{\n\t\"appid\"\t\t\"2073620\"\n\t\"name\"\t\t\"Jogo: Infinito\"\n\t\"installdir\"\t\t\"JInfinito\"\n}\n";
        fs::write(apps.join("appmanifest_2073620.acf"), manifest).unwrap();
        let known = program(&apps.join(r"common\JInfinito\Binaries\Win64\UAGame.exe"), false).game();
        let unknown = program(&apps.join(r"common\Outro\outro.exe"), false).game();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!((known.as_deref(), unknown.as_deref()), (Some("Jogo: Infinito"), Some("Outro")));
    }

    #[test]
    fn a_store_folder_names_the_game_and_its_launcher_is_not_one() {
        let game = |path: &str| program(Path::new(path), false).game();
        assert_eq!(game(r"F:\Riot Games\League of Legends\Game\League of Legends.exe").as_deref(), Some("League of Legends"));
        assert_eq!(game(r"C:\Program Files\Epic Games\Fortnite\Binaries\Fortnite.exe").as_deref(), Some("Fortnite"));
        assert_eq!(game(r"F:\Riot Games\Riot Client\RiotClientServices.exe"), None);
        assert_eq!(game(r"C:\Program Files\Editor\editor.exe"), None);
    }

    #[test]
    fn outside_the_stores_only_who_fills_the_screen_is_a_game() {
        let path = Path::new(r"C:\Jogos\Corrida\corrida.exe");
        assert_eq!(program(path, true).game().as_deref(), Some("Título da janela"));
        assert_eq!(program(path, false).game(), None);
        assert_eq!(program(Path::new(r"C:\Program Files\Google\Chrome\Application\chrome.exe"), true).game(), None);
    }

    #[test]
    fn the_product_name_is_read_from_the_program() {
        let explorer = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("explorer.exe");
        assert!(product_name(&explorer).unwrap().contains("Windows"));
        assert_eq!(product_name(Path::new(r"C:\não existe.exe")), None);
    }
}
