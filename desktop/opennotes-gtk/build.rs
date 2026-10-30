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

    // One block of custom properties per scheme: every role plus the desktop roles, resolved.
    let block = |scheme: &str| -> String {
        let roles = palette[scheme].as_object().expect("roles");
        let mut css = String::new();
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
        css
    };
    let css = |scheme: &str| {
        format!(
            "/* Generated from design/palette.json. Do not edit. */\n:root {{\n{}}}\n",
            block(scheme)
        )
    };

    // Colors needed outside CSS (text view tags, the pairing QR code).
    let hex = |scheme: &str, role: &str| palette[scheme][role].as_str().unwrap().to_owned();
    let mut rust = String::from("// Generated from design/palette.json. Do not edit.\n");
    for (name, role) in [
        ("PRIMARY", "primary"),
        ("ON_PRIMARY", "onPrimary"),
        ("PRIMARY_CONTAINER", "primaryContainer"),
        ("ON_SURFACE", "onSurface"),
        ("SURFACE_CONTAINER_LOWEST", "surfaceContainerLowest"),
        ("SURFACE_CONTAINER_HIGHEST", "surfaceContainerHighest"),
        ("TERTIARY", "tertiary"),
    ] {
        for scheme in ["light", "dark"] {
            rust += &format!(
                "pub const {}_{name}: &str = {:?};\n",
                scheme.to_uppercase(),
                hex(scheme, role)
            );
        }
    }

    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("palette-light.css"), css("light")).unwrap();
    std::fs::write(out.join("palette-dark.css"), css("dark")).unwrap();
    std::fs::write(out.join("palette.rs"), rust).unwrap();
}
