//! Põe o ícone e o nome do programa no executável do Windows.

fn main() -> std::io::Result<()> {
    let icon = "../../assets/icons/rewindeck.ico";
    println!("cargo::rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows") {
        // O Gerenciador de Tarefas e os ajustes da bandeja mostram a descrição, não o nome do arquivo.
        winresource::WindowsResource::new().set_icon(icon).set("ProductName", "Rewindeck").set("FileDescription", "Rewindeck").compile()?;
    }
    Ok(())
}
