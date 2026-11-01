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

/// The commit the app is built from ("a1b2c3d", "-dirty" with uncommitted changes), shown in
/// Settings → About; "unknown" outside a git checkout.
fn commit() -> String {
    for path in ["../../.git/HEAD", "../../.git/index", "../../.git/refs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    std::process::Command::new("git")
        .args(["describe", "--always", "--dirty", "--abbrev=7", "--exclude=*"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

fn main() {
    println!("cargo:rustc-env=OPENNOTES_COMMIT={}", commit());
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
}
