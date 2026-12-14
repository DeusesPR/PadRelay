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
        #[cfg(windows)]
        if env::var("TARGET").unwrap().ends_with("windows-msvc") {
            windows_resources(&out);
        }
        println!("cargo:rerun-if-changed=src/raster.rs");
        for name in ["front", "rear"] {
            let path = format!("../standalone/art/{name}.png");
            println!("cargo:rerun-if-changed={path}");
            let w = raster::THUMB;
            let mut small = vec![0; (w * raster::height(w) * 4) as usize];
            raster::render_png(&fs::read(path).unwrap(), w, &mut small);
            fs::write(out.join(format!("{name}.rgba")), small).unwrap();
        }
    }
}

// File Explorer, the task switcher and shortcuts should show the same identity
// as the window. The MSVC toolchain already requires the Windows SDK.
#[cfg(all(windows, feature = "editor"))]
fn windows_resources(out: &std::path::Path) {
    use std::{env, fs, path::PathBuf, process::Command};
    const ICON: &str = "../assets/logo/padrelay.ico";
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkVerBinPath");
    fs::copy(ICON, out.join("padrelay.ico")).expect("copy app icon");
    let version = env!("CARGO_PKG_VERSION");
    let parts = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        "0",
    ]
    .join(",");
    let rc = env::var_os("RC")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("WindowsSdkVerBinPath")
                .map(|p| PathBuf::from(p).join("x64/rc.exe"))
                .filter(|p| p.is_file())
        })
        .or_else(|| {
            let kits = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
            fs::read_dir(kits)
                .ok()?
                .flatten()
                .map(|entry| entry.path().join("x64/rc.exe"))
                .filter(|path| path.is_file())
                .max()
        })
        .unwrap_or_else(|| "rc.exe".into());
    for (bin, filename, description) in [
        ("padrelay", "PadRelay-Next.exe", "PadRelay Next"),
        (
            "padrelay-cli",
            "PadRelay-Next-CLI.exe",
            "PadRelay Next terminal tools",
        ),
    ] {
        let src = format!("{bin}.rc");
        let obj = format!("{bin}.res");
        let resource = format!(
            r#"1 ICON "padrelay.ico"
1 VERSIONINFO
FILEVERSION {parts}
PRODUCTVERSION {parts}
FILEFLAGSMASK 0x3fL
FILEFLAGS {flags}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "PadRelay contributors\0"
            VALUE "FileDescription", "{description}\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "{bin}\0"
            VALUE "OriginalFilename", "{filename}\0"
            VALUE "ProductName", "PadRelay Next\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
            flags = if env!("CARGO_PKG_VERSION_PRE").is_empty() {
                0
            } else {
                2
            }
        );
        fs::write(out.join(&src), resource).expect("write version resource");
        let status = Command::new(&rc)
            .current_dir(out)
            .args(["/nologo", "/fo", &obj, &src])
            .status()
            .expect("run Windows SDK resource compiler (set RC to rc.exe)");
        assert!(
            status.success(),
            "compile Windows application icon and version"
        );
        println!(
            "cargo:rustc-link-arg-bin={bin}={}",
            out.join(&obj).display()
        );
    }
}
