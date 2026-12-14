// Make a small, premultiplied first frame at build time so launching and
// restoring the editor do not require decoding both full-resolution images.
#[cfg(feature = "editor")]
#[path = "src/raster.rs"]
mod raster;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "editor")]
    {
        use std::{env, fs, path::PathBuf};
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
        println!("cargo:rerun-if-changed=src/raster.rs");
        for name in ["front", "rear"] {
            let path = format!("../standalone/art/{name}.png");
            println!("cargo:rerun-if-changed={path}");
            let rgba = raster::decode(&fs::read(path).unwrap());
            let small = raster::resize(&rgba, raster::MASTER, raster::THUMB);
            fs::write(out.join(format!("{name}.rgba")), small).unwrap();
        }
    }
}
