//! Embedded OFL fonts, 24x24 Lucide-style stroke SVG icons, and Penpot brand/ambient SVGs for GPUI.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

macro_rules! lucide_svg {
    ($body:expr) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">"#,
            $body,
            "</svg>"
        )
    };
}

/// All bundled monochrome stroke SVG icons served under `"icons/<name>.svg"`.
const ICON_ASSETS: &[(&str, &str)] = &[
    (
        "icons/terminal.svg",
        lucide_svg!(
            r#"<polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/>"#
        ),
    ),
    (
        "icons/network.svg",
        lucide_svg!(
            r#"<rect x="16" y="16" width="6" height="6" rx="1"/><rect x="2" y="16" width="6" height="6" rx="1"/><rect x="9" y="2" width="6" height="6" rx="1"/><path d="M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3"/><path d="M12 12V8"/>"#
        ),
    ),
    (
        "icons/server.svg",
        lucide_svg!(
            r#"<rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/>"#
        ),
    ),
    (
        "icons/folder.svg",
        lucide_svg!(
            r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#
        ),
    ),
    (
        "icons/folder-open.svg",
        lucide_svg!(
            r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#
        ),
    ),
    (
        "icons/file.svg",
        lucide_svg!(
            r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>"#
        ),
    ),
    (
        "icons/shield.svg",
        lucide_svg!(
            r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#
        ),
    ),
    (
        "icons/cpu.svg",
        lucide_svg!(
            r#"<rect width="16" height="16" x="4" y="4" rx="2"/><rect width="6" height="6" x="9" y="9" rx="1"/><path d="M15 2v2"/><path d="M15 20v2"/><path d="M2 15h2"/><path d="M2 9h2"/><path d="M20 15h2"/><path d="M20 9h2"/><path d="M9 2v2"/><path d="M9 20v2"/>"#
        ),
    ),
    (
        "icons/play.svg",
        lucide_svg!(r#"<polygon points="6 3 20 12 6 21 6 3"/>"#),
    ),
    (
        "icons/settings.svg",
        lucide_svg!(
            r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#
        ),
    ),
    (
        "icons/search.svg",
        lucide_svg!(r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#),
    ),
    (
        "icons/plus.svg",
        lucide_svg!(r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#),
    ),
    (
        "icons/x.svg",
        lucide_svg!(r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#),
    ),
    (
        "icons/columns.svg",
        lucide_svg!(r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/>"#),
    ),
    (
        "icons/radio.svg",
        lucide_svg!(
            r#"<path d="M4.9 19.1C1 15.2 1 8.8 4.9 4.9"/><path d="M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5"/><circle cx="12" cy="12" r="2"/><path d="M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5"/><path d="M19.1 4.9C23 8.8 23 15.1 19.1 19"/>"#
        ),
    ),
    (
        "icons/users.svg",
        lucide_svg!(
            r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"#
        ),
    ),
    (
        "icons/copy.svg",
        lucide_svg!(
            r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
        ),
    ),
    (
        "icons/check.svg",
        lucide_svg!(r#"<path d="M20 6 9 17l-5-5"/>"#),
    ),
    (
        "icons/lock.svg",
        lucide_svg!(
            r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#
        ),
    ),
    (
        "icons/unlock.svg",
        lucide_svg!(
            r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/>"#
        ),
    ),
    (
        "icons/refresh.svg",
        lucide_svg!(
            r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
        ),
    ),
    (
        "icons/trash.svg",
        lucide_svg!(
            r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/><line x1="10" x2="10" y1="11" y2="17"/><line x1="14" x2="14" y1="11" y2="17"/>"#
        ),
    ),
    (
        "icons/edit.svg",
        lucide_svg!(
            r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#
        ),
    ),
    (
        "icons/upload.svg",
        lucide_svg!(
            r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" x2="12" y1="3" y2="15"/>"#
        ),
    ),
    (
        "icons/download.svg",
        lucide_svg!(
            r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/>"#
        ),
    ),
    (
        "icons/chevron-right.svg",
        lucide_svg!(r#"<path d="m9 18 6-6-6-6"/>"#),
    ),
    (
        "icons/chevron-left.svg",
        lucide_svg!(r#"<path d="m15 18-6-6 6-6"/>"#),
    ),
    (
        "icons/chevron-up.svg",
        lucide_svg!(r#"<path d="m18 15-6-6-6 6"/>"#),
    ),
    (
        "icons/chevron-down.svg",
        lucide_svg!(r#"<path d="M6 9l6 6 6-6"/>"#),
    ),
    (
        "icons/key.svg",
        lucide_svg!(
            r#"<path d="m15.5 7.5 2.3 2.3a1 1 0 0 0 1.4 0l2.1-2.1a1 1 0 0 0 0-1.4L19 4"/><path d="m21 2-9.6 9.6"/><circle cx="7.5" cy="15.5" r="5.5"/>"#
        ),
    ),
    (
        "icons/globe.svg",
        lucide_svg!(
            r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#
        ),
    ),
    (
        "icons/sidebar.svg",
        lucide_svg!(r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/>"#),
    ),
    (
        "icons/alert.svg",
        lucide_svg!(
            r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
        ),
    ),
    (
        "icons/sliders.svg",
        lucide_svg!(
            r#"<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>"#
        ),
    ),
    (
        "icons/zap.svg",
        lucide_svg!(
            r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>"#
        ),
    ),
    (
        "icons/arrow-up.svg",
        lucide_svg!(r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#),
    ),
    (
        "icons/external-link.svg",
        lucide_svg!(
            r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
        ),
    ),
    (
        "icons/dock-in.svg",
        lucide_svg!(
            r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 15h18"/><path d="m15 8-3 3-3-3"/>"#
        ),
    ),
    (
        "icons/clock.svg",
        lucide_svg!(r#"<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>"#),
    ),
];

/// Full-color Penpot brand and ambient Spatial Canvas SVGs served under `"brand/*"` and `"bg/*"`.
const GRAPHIC_ASSETS: &[(&str, &str)] = &[
    (
        "brand/logo.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="28" viewBox="0 0 28 28" fill="none"><defs><radialGradient id="bssh-logo-glow" cx="50%" cy="28%" r="72%"><stop offset="0%" stop-color="#67A89E" stop-opacity="0.16"/><stop offset="100%" stop-color="#67A89E" stop-opacity="0"/></radialGradient></defs><circle cx="14" cy="14" r="12.75" fill="#131A24" stroke="#67A89E" stroke-opacity="0.42" stroke-width="1.15"/><circle cx="14" cy="14" r="12.15" fill="url(#bssh-logo-glow)"/><path d="M8.0 10.2 L12.2 14 L8.0 17.8" stroke="#F4F7FA" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/><rect x="14.3" y="12.1" width="1.4" height="3.8" rx="0.7" fill="#67A89E" fill-opacity="0.58"/><rect x="16.5" y="9.2" width="1.4" height="9.6" rx="0.7" fill="#67A89E"/><rect x="18.7" y="11.0" width="1.4" height="6.0" rx="0.7" fill="#67A89E" fill-opacity="0.74"/></svg>"##,
    ),
    (
        "bg/aurora.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1440 900" preserveAspectRatio="none"><defs><radialGradient id="aurora-tl" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#497A73" stop-opacity="0.065"/><stop offset="50%" stop-color="#497A73" stop-opacity="0.028"/><stop offset="100%" stop-color="#497A73" stop-opacity="0"/></radialGradient><radialGradient id="aurora-tr" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#4E6B85" stop-opacity="0.06"/><stop offset="50%" stop-color="#4E6B85" stop-opacity="0.025"/><stop offset="100%" stop-color="#4E6B85" stop-opacity="0"/></radialGradient><radialGradient id="aurora-bc" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="#3C635E" stop-opacity="0.055"/><stop offset="50%" stop-color="#3C635E" stop-opacity="0.022"/><stop offset="100%" stop-color="#3C635E" stop-opacity="0"/></radialGradient></defs><ellipse cx="260" cy="150" rx="560" ry="380" fill="url(#aurora-tl)"/><ellipse cx="1190" cy="170" rx="540" ry="360" fill="url(#aurora-tr)"/><ellipse cx="720" cy="800" rx="640" ry="340" fill="url(#aurora-bc)"/></svg>"##,
    ),
    (
        "bg/bayesian-curve.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="420" height="68" viewBox="0 0 420 68" fill="none"><defs><linearGradient id="bayesian-curve-fill" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#67A89E" stop-opacity="0.16"/><stop offset="70%" stop-color="#67A89E" stop-opacity="0.04"/><stop offset="100%" stop-color="#67A89E" stop-opacity="0"/></linearGradient></defs><path d="M 0 58 C 52 58, 90 35, 136 35 C 162 35, 174 42, 198 42 C 234 42, 256 15, 298 15 C 340 15, 372 56, 420 56 L 420 68 L 0 68 Z" fill="url(#bayesian-curve-fill)"/><path d="M 0 58 C 52 58, 90 35, 136 35 C 162 35, 174 42, 198 42 C 234 42, 256 15, 298 15 C 340 15, 372 56, 420 56" stroke="#67A89E" stroke-width="1.5" stroke-linecap="round"/><circle cx="136" cy="35" r="5.5" fill="#67A89E" fill-opacity="0.18"/><circle cx="136" cy="35" r="2.2" fill="#67A89E"/><circle cx="298" cy="15" r="7" fill="#67A89E" fill-opacity="0.22"/><circle cx="298" cy="15" r="2.6" fill="#E8ECF1" stroke="#67A89E" stroke-width="1.2"/></svg>"##,
    ),
];

/// Bundled OFL TrueType font files registered into GPUI's text system at startup.
const EMBEDDED_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/NotoSans-Regular.ttf"),
    include_bytes!("../assets/fonts/NotoSans-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
];

/// Compile-time embedded GPUI [`AssetSource`] serving SVG icons, brand marks, and ambient graphics.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmbeddedAssets;

impl EmbeddedAssets {
    fn all_assets() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
        ICON_ASSETS.iter().chain(GRAPHIC_ASSETS.iter())
    }
}

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes = Self::all_assets().find_map(|(asset_path, svg)| {
            (*asset_path == path).then_some(Cow::Borrowed(svg.as_bytes()))
        });
        Ok(bytes)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_end_matches('/');
        let entries = Self::all_assets()
            .filter(|(asset_path, _)| {
                prefix.is_empty()
                    || *asset_path == path
                    || asset_path
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .map(|(asset_path, _)| SharedString::new_static(asset_path))
            .collect();
        Ok(entries)
    }
}

/// Registers the bundled Noto Sans and JetBrains Mono TrueType fonts with GPUI.
///
/// Logs a warning on failure and never panics so startup remains resilient if a
/// platform text backend rejects a font face.
pub fn register_embedded_fonts(cx: &mut App) {
    let fonts = EMBEDDED_FONTS
        .iter()
        .map(|bytes| Cow::Borrowed(*bytes))
        .collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        tracing::warn!(error = %err, "failed to register embedded fonts with GPUI text system");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUIRED_ICONS: &[&str] = &[
        "terminal",
        "network",
        "server",
        "folder",
        "folder-open",
        "file",
        "shield",
        "cpu",
        "play",
        "settings",
        "search",
        "plus",
        "x",
        "columns",
        "radio",
        "users",
        "copy",
        "check",
        "lock",
        "unlock",
        "refresh",
        "trash",
        "edit",
        "upload",
        "download",
        "chevron-right",
        "chevron-left",
        "chevron-up",
        "chevron-down",
        "key",
        "globe",
        "sidebar",
        "alert",
        "sliders",
        "zap",
        "arrow-up",
        "external-link",
        "dock-in",
        "clock",
    ];

    #[test]
    fn every_required_icon_loads_valid_svg() {
        let assets = EmbeddedAssets;
        for name in REQUIRED_ICONS {
            let path = format!("icons/{name}.svg");
            let loaded = assets
                .load(&path)
                .expect("asset load should succeed")
                .unwrap_or_else(|| panic!("missing embedded icon: {path}"));
            let svg = std::str::from_utf8(&loaded)
                .unwrap_or_else(|err| panic!("icon {path} is not valid UTF-8: {err}"));

            assert!(
                svg.starts_with("<svg "),
                "icon {path} must start with <svg opening tag"
            );
            assert!(
                svg.contains(r#"xmlns="http://www.w3.org/2000/svg""#),
                "icon {path} missing SVG XML namespace"
            );
            assert!(
                svg.contains(r#"viewBox="0 0 24 24""#),
                "icon {path} missing 24x24 viewBox"
            );
            assert!(
                svg.contains(r#"stroke="currentColor""#),
                "icon {path} missing currentColor stroke"
            );
            assert!(
                svg.ends_with("</svg>"),
                "icon {path} must end with </svg> closing tag"
            );
        }
    }

    #[test]
    fn missing_icon_returns_none_and_list_filters_by_prefix() {
        let assets = EmbeddedAssets;
        assert!(
            assets
                .load("icons/does-not-exist.svg")
                .expect("load should not error")
                .is_none()
        );

        let all = assets.list("").expect("list root should succeed");
        let icons = assets.list("icons").expect("list icons should succeed");
        let icons_slash = assets.list("icons/").expect("list icons/ should succeed");
        let brand = assets.list("brand").expect("list brand should succeed");
        let bg = assets.list("bg").expect("list bg should succeed");
        let empty = assets.list("other").expect("list other should succeed");

        assert_eq!(all.len(), REQUIRED_ICONS.len() + GRAPHIC_ASSETS.len());
        assert_eq!(icons.len(), REQUIRED_ICONS.len());
        assert_eq!(icons_slash.len(), REQUIRED_ICONS.len());
        assert_eq!(brand.len(), 1);
        assert_eq!(bg.len(), 2);
        assert!(empty.is_empty());
    }

    #[test]
    fn brand_and_ambient_svgs_load_valid_markup() {
        let assets = EmbeddedAssets;

        let logo = assets
            .load("brand/logo.svg")
            .expect("logo load should succeed")
            .expect("missing brand/logo.svg");
        let logo_svg = std::str::from_utf8(&logo).expect("brand/logo.svg must be UTF-8");
        assert!(logo_svg.starts_with("<svg "));
        assert!(logo_svg.contains(r#"viewBox="0 0 28 28""#));
        assert!(logo_svg.contains("#131A24"));
        assert!(logo_svg.contains("#67A89E"));
        assert!(logo_svg.contains("#F4F7FA"));
        assert!(logo_svg.ends_with("</svg>"));

        let aurora = assets
            .load("bg/aurora.svg")
            .expect("aurora load should succeed")
            .expect("missing bg/aurora.svg");
        let aurora_svg = std::str::from_utf8(&aurora).expect("bg/aurora.svg must be UTF-8");
        assert!(aurora_svg.starts_with(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1440 900" preserveAspectRatio="none">"#
        ));
        assert!(aurora_svg.contains("<radialGradient"));
        assert!(aurora_svg.contains("#497A73"));
        assert!(aurora_svg.contains("#4E6B85"));
        assert!(aurora_svg.contains("#3C635E"));
        assert!(aurora_svg.ends_with("</svg>"));

        let curve = assets
            .load("bg/bayesian-curve.svg")
            .expect("bayesian-curve load should succeed")
            .expect("missing bg/bayesian-curve.svg");
        let curve_svg = std::str::from_utf8(&curve).expect("bg/bayesian-curve.svg must be UTF-8");
        assert!(curve_svg.starts_with("<svg "));
        assert!(curve_svg.contains(r#"viewBox="0 0 420 68""#));
        assert!(curve_svg.contains("#67A89E"));
        assert!(curve_svg.contains(r#"stroke-width="1.5""#));
        assert!(curve_svg.contains("<linearGradient"));
        assert!(curve_svg.ends_with("</svg>"));
    }

    #[test]
    fn embedded_fonts_are_valid_ttf_payloads() {
        assert_eq!(EMBEDDED_FONTS.len(), 6);
        for (idx, bytes) in EMBEDDED_FONTS.iter().enumerate() {
            assert!(
                bytes.len() > 1024,
                "embedded font #{idx} unexpectedly small: {} bytes",
                bytes.len()
            );
            assert_eq!(
                &bytes[..4],
                &[0x00, 0x01, 0x00, 0x00],
                "embedded font #{idx} missing TrueType sfnt header"
            );
        }
    }
}
