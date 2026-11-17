//! Bundles the icons as a GResource and generates the palette CSS from design/palette.json,
//! the color palette shared by all Open Notes apps.

use std::fmt::Write as _;

fn kebab(name: &str) -> String {
    name.chars().fold(String::new(), |mut out, c| {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
        out
    })
}

fn main() {
    glib_build_tools::compile_resources(
        &["data"],
        "data/resources.gresource.xml",
        "opennotes.gresource",
    );

    let palette_path = "../../design/palette.json";
    println!("cargo:rerun-if-changed={palette_path}");
    let palette: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(palette_path).expect("design/palette.json"))
            .expect("valid palette JSON");

    let themes = palette["themes"].as_array().expect("themes");
    let default = palette["default"].as_str().expect("default theme");
    assert!(
        themes.iter().any(|t| t["id"] == default),
        "default theme {default} is missing"
    );

    // One block of custom properties per theme and scheme: every role plus the desktop roles,
    // resolved, and the swatches of all themes for the settings dialog.
    let block = |theme: &serde_json::Value, scheme: &str| -> String {
        let roles = theme[scheme].as_object().expect("roles");
        let mut css =
            String::from("/* Generated from design/palette.json. Do not edit. */\n:root {\n");
        for (role, value) in roles {
            writeln!(
                css,
                "  --palette-{}: {};",
                kebab(role),
                value.as_str().unwrap()
            )
            .unwrap();
        }
        for (name, role) in palette["desktop"][scheme]
            .as_object()
            .expect("desktop roles")
        {
            let value = roles
                .get(role.as_str().unwrap())
                .unwrap_or_else(|| panic!("unknown role {role}"));
            writeln!(
                css,
                "  --palette-{}: {};",
                kebab(name),
                value.as_str().unwrap()
            )
            .unwrap();
        }
        css += "}\n";
        for other in themes {
            writeln!(
                css,
                ".theme-swatch.theme-{} {{ background-color: {}; }}",
                other["id"].as_str().unwrap(),
                other[scheme]["primary"].as_str().unwrap()
            )
            .unwrap();
        }
        css
    };

    // Per theme: the CSS blocks and the colors needed outside CSS (text view tags, the pairing
    // QR code).
    let roles = [
        ("primary", "primary"),
        ("on_primary", "onPrimary"),
        ("primary_container", "primaryContainer"),
        ("on_surface", "onSurface"),
        ("surface_container_lowest", "surfaceContainerLowest"),
        ("surface_container_highest", "surfaceContainerHighest"),
        ("tertiary", "tertiary"),
    ];
    let mut rust = String::from(
        "// Generated from design/palette.json. Do not edit.\n\n\
         /// The colors of one theme's light or dark scheme.\n\
         pub struct Scheme {\n",
    );
    for (field, _) in roles {
        writeln!(rust, "    pub {field}: &'static str,").unwrap();
    }
    rust += "    /// The `--palette-*` custom properties and the swatches.\n    pub css: &'static str,\n}\n\n";
    rust += "/// A color theme with its light and dark scheme.\npub struct Theme {\n    /// Stored in `settings.json`; never renamed.\n    pub id: &'static str,\n    pub name: &'static str,\n    pub light: Scheme,\n    pub dark: Scheme,\n}\n\n";
    writeln!(rust, "pub const DEFAULT_THEME: &str = {default:?};\n").unwrap();
    rust += "pub static THEMES: &[Theme] = &[\n";
    for theme in themes {
        writeln!(
            rust,
            "    Theme {{\n        id: {:?},\n        name: {:?},",
            theme["id"].as_str().unwrap(),
            theme["name"].as_str().unwrap()
        )
        .unwrap();
        for scheme in ["light", "dark"] {
            writeln!(rust, "        {scheme}: Scheme {{").unwrap();
            for (field, role) in roles {
                writeln!(
                    rust,
                    "            {field}: {:?},",
                    theme[scheme][role].as_str().expect(role)
                )
                .unwrap();
            }
            writeln!(
                rust,
                "            css: {:?},\n        }},",
                block(theme, scheme)
            )
            .unwrap();
        }
        rust += "    },\n";
    }
    rust += "];\n";

    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("palette.rs"), rust).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon(&out);
    }
}

/// Windows: the app icon in the .exe (Explorer, taskbar, Start menu), compiled with MSYS2's
/// windres (desktop/README.md, "Windows"). Without windres the .exe just has no icon.
fn windows_icon(out: &std::path::Path) {
    let ico = std::path::Path::new("../packaging/com.example.OpenNotes.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let ico = std::fs::canonicalize(ico).expect("desktop/packaging/com.example.OpenNotes.ico");
    let rc = out.join("icon.rc");
    let obj = out.join("icon.o");
    let path = ico.to_string_lossy().replace('\\', "/");
    let path = path.trim_start_matches("//?/");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).unwrap();
    let status = std::process::Command::new("windres")
        .arg(&rc)
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&obj)
        .status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bin=open-notes={}", obj.display()),
        _ => println!("cargo:warning=windres failed: open-notes.exe gets no icon"),
    }
}
