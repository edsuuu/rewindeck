//! Gera `crates/win/src/encode/nvenc_sys.rs` do cabeçalho público do NVENC, que tem licença MIT.
//!
//! O cabeçalho não fica no repositório. O que foi usado, de onde veio e a soma dele estão em `docs/decisoes.md`.
//!
//! ```sh
//! CARGO_TARGET_DIR=target/tools LIBCLANG_PATH=/Library/Developer/CommandLineTools/usr/lib \
//!   cargo run --locked --manifest-path tools/nvenc-bindgen/Cargo.toml -- caminho/nvEncodeAPI.h
//! cargo fmt
//! ```

use std::{env, error::Error, fs, path::Path};

const GUIDS: [&str; 7] = [
    "NV_ENC_CODEC_H264_GUID",
    "NV_ENC_CODEC_HEVC_GUID",
    "NV_ENC_CODEC_AV1_GUID",
    "NV_ENC_H264_PROFILE_HIGH_GUID",
    "NV_ENC_HEVC_PROFILE_MAIN_GUID",
    "NV_ENC_AV1_PROFILE_MAIN_GUID",
    "NV_ENC_PRESET_P4_GUID",
];

fn main() -> Result<(), Box<dyn Error>> {
    let header = env::args().nth(1).ok_or("falta o caminho do nvEncodeAPI.h")?;
    let folder = Path::new(&header).parent().ok_or("caminho sem pasta")?.to_str().ok_or("caminho fora do UTF-8")?;
    let here = env!("CARGO_MANIFEST_DIR");
    let root = Path::new(here).join("../..").canonicalize()?;

    let bindings = bindgen::Builder::default()
        .header(format!("{here}/include/versions.h"))
        .clang_args(["--target=x86_64-pc-windows-msvc", "-nostdinc", &format!("-I{here}/include"), &format!("-I{folder}")])
        .allowlist_type("_?NV_ENCODE_API_FUNCTION_LIST|NV_ENC_BUFFER_FORMAT|NV_ENC_TUNING_INFO|NV_ENC_PIC_FLAGS")
        .allowlist_type("NV_ENC_VUI_.*|NV_ENC_PARAMS_RC_MODE|NV_ENC_CONFIG_(H264|HEVC|AV1)")
        .allowlist_var("NV_ENC.*_VERSION|API_VERSION|NVENC_INFINITE_GOPLENGTH")
        .blocklist_type("_?GUID")
        // O que o produto não usa fica só com o tamanho.
        .opaque_type("_NV_ENC_(CAPS_PARAM|EVENT_PARAMS|SEQUENCE_PARAM_PAYLOAD|STAT|RESTORE_.*|LOOKAHEAD_.*|CREATE_INPUT_.*|LOCK_INPUT_.*)")
        .opaque_type("_NV_ENC_(.*_?MV_BUFFER|MEONLY_PARAMS|CONFIG_.*_MEONLY|RECONFIGURE_PARAMS|TIME_CODE|CLOCK_.*|FILM_GRAIN_.*|FENCE_.*)")
        .opaque_type("_NV_ENC_(PIC_PARAMS_.*|CODEC_PIC_PARAMS)|_NVENC_EXTERNAL_.*")
        .raw_line("use windows::core::GUID;")
        .generate_comments(false)
        .prepend_enum_name(false)
        .derive_debug(false)
        .derive_default(true)
        .rust_target(bindgen::RustTarget::stable(97, 0).map_err(|error| error.to_string())?)
        .rust_edition(bindgen::RustEdition::Edition2024)
        .rustfmt_configuration_file(Some(root.join("rustfmt.toml")))
        .generate()?;

    let text = fs::read_to_string(&header)?;
    let guids = GUIDS.map(|name| guid(&text, name)).into_iter().collect::<Result<String, _>>()?;
    let output = root.join("crates/win/src/encode/nvenc_sys.rs");
    let intro = "// Gerado por tools/nvenc-bindgen do cabeçalho do NVENC 12.1. Não edite.\n// Licença em NVENC-LICENSE.txt.\n\n";
    fs::write(output, format!("{intro}{bindings}\n{guids}"))?;
    Ok(())
}

/// O bindgen só declara as constantes GUID, sem o valor. Aqui ele sai do texto do cabeçalho.
fn guid(header: &str, name: &str) -> Result<String, String> {
    let missing = || format!("{name} não está no cabeçalho como se esperava");
    let start = header.find(&format!("static const GUID {name}")).ok_or_else(missing)?;
    let value = header[start..].split_once('{').and_then(|(_, rest)| rest.split_once(';')).ok_or_else(missing)?.0;
    let parts: Vec<_> = value
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| u32::from_str_radix(part.trim_start_matches("0x"), 16).map_err(|_| missing()))
        .collect::<Result<_, _>>()?;
    let [first, second, third, rest @ ..] = parts.as_slice() else { return Err(missing()) };
    if rest.len() != 8 {
        return Err(missing());
    }
    let rest: Vec<_> = rest.iter().map(|byte| format!("{byte:#04x}")).collect();
    Ok(format!("pub const {name}: GUID = GUID::from_values({first:#010x}, {second:#06x}, {third:#06x}, [{}]);\n", rest.join(", ")))
}
