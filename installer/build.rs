use flate2::Compression;
use flate2::write::ZlibEncoder;
use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root_dir = manifest_dir.parent().expect("lumen root dir");
    let browser_exe = root_dir.join("target").join("release").join("lumen.exe");
    let ico_path = root_dir.join("src").join("assets").join("lumen.ico");

    println!("cargo:rerun-if-changed={}", browser_exe.display());
    println!("cargo:rerun-if-changed={}", ico_path.display());

    if !browser_exe.exists() {
        panic!(
            "Missing release browser binary at {}. Run `cargo build --release` in lumen first.",
            browser_exe.display()
        );
    }
    if !ico_path.exists() {
        panic!("Missing app icon at {}", ico_path.display());
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let payload_path = out_dir.join("lumen_payload.zlib");

    let mut input = File::open(&browser_exe).expect("open lumen.exe");
    let out_file = File::create(&payload_path).expect("create lumen_payload.zlib");
    let mut encoder = ZlibEncoder::new(out_file, Compression::best());
    io::copy(&mut input, &mut encoder).expect("compress lumen.exe");
    encoder.finish().expect("finish zlib").flush().expect("flush");

    let manifest_path = out_dir.join("lumen_setup.manifest");
    fs::write(
        &manifest_path,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="Lumen.Browser.Setup" type="win32"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#,
    )
    .expect("write manifest");

    let rc_path = out_dir.join("lumen_setup.rc");
    let res_path = out_dir.join("lumen_setup.res");
    let ico_esc = ico_path.to_string_lossy().replace('\\', "\\\\");
    let man_esc = manifest_path.to_string_lossy().replace('\\', "\\\\");
    fs::write(
        &rc_path,
        format!("1 ICON \"{ico_esc}\"\n1 24 \"{man_esc}\"\n"),
    )
    .expect("write lumen_setup.rc");

    let rc_exe = find_rc_exe().expect("Could not locate rc.exe");
    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("run rc.exe");
    if !status.success() {
        panic!("rc.exe failed with status {status}");
    }

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(output) = Command::new("where.exe").arg("rc.exe").output() {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(first) = stdout.lines().map(str::trim).find(|l| !l.is_empty()) {
                let p = PathBuf::from(first);
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }

    let arch_dir = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    for root in [
        Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin"),
        Path::new(r"C:\Program Files\Windows Kits\10\bin"),
    ] {
        if let Ok(entries) = fs::read_dir(root) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            dirs.reverse();
            for ver_dir in dirs {
                let candidate = ver_dir.join(arch_dir).join("rc.exe");
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}
