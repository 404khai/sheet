use std::{fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../web/dist");
    for folder in ["font", "shader"] { fs::create_dir_all(out.join(folder))?; }
    for file in ["app.wasm.gz", "app.js.gz", "index.html"] {
        fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web").join(file), out.join(file))?;
    }
    let interface = "allo-interface.ttf.gz";
    fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web").join(interface), out.join("font").join(interface))?;
    for face in sheet_render::fonts::FACE_FILES {
        fs::write(out.join("font").join(face.file), sheet_render::fonts::file(face.file).ok_or(face.file)?)?;
    }
    for shader in sheet_shaders::all() {
        fs::write(out.join("shader").join(&shader.name), sheet_shaders::element::wgsl(shader)?)?;
    }
    Ok(())
}
