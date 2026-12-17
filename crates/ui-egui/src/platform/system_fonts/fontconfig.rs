//! Discover font files in configured directories, including Nix store paths.
//!
//! Only the existing fallback filenames are selected by the caller. Font bytes are still
//! checked for size and glyph coverage there; no font is copied or embedded.

use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};

// A configured directory may contain unrelated files or symlink cycles: each directory and config is visited once (by its canonical
// path), so the walk ends on any tree; every entry is read (item 76: the walk stopped at 32,768 entries and 256 configs, and a font past
// them was never found, without a word).
// AGREED LIMIT (owner, 2026-11-28): includes 16 deep; a config file of 1 MiB — the fontconfig includes followed (recursively) and the size of
// one config read; past them it is skipped and logged — why: item 26 rule 5 (classified in item 76) — necessary because the includes are
// followed by recursion (a deeper chain could exhaust the stack) and a config is read whole; fontconfig's own files are a few KiB.
const MAX_DEPTH: usize = 16;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(Default)]
struct Directories {
    dirs: Vec<PathBuf>,
    seen: HashSet<PathBuf>,
}

impl Directories {
    fn include(&mut self, path: &Path, depth: usize) {
        if depth > MAX_DEPTH {
            log::warn!("interface font directories: {} is included more than {MAX_DEPTH} levels deep; not read", path.display());
            return;
        }
        let Ok(canonical) = path.canonicalize() else { return };
        if self.seen.contains(&canonical) {
            return;
        }
        if canonical.is_dir() {
            self.seen.insert(canonical);
            let Ok(entries) = std::fs::read_dir(path) else { return };
            let mut configs = Vec::new();
            for entry in entries {
                let Ok(entry) = entry else { continue };
                // Fontconfig directory includes accept digit-prefixed *.conf only.
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if name.as_bytes().first().is_some_and(u8::is_ascii_digit) && name.ends_with(".conf") && entry.path().is_file() {
                    configs.push(entry.path());
                }
            }
            configs.sort();
            for config in configs {
                self.include(&config, depth + 1);
            }
            return;
        }
        if !canonical.is_file() {
            return;
        }
        self.seen.insert(canonical);
        let Ok(file) = std::fs::File::open(path) else { return };
        let mut bytes = Vec::new();
        if file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > MAX_CONFIG_BYTES {
            log::warn!("interface font directories: {} is not read (unreadable, or larger than {MAX_CONFIG_BYTES} bytes)", path.display());
            return;
        }
        let Ok(xml) = String::from_utf8(bytes) else { return };
        let parts = match fontconfig_parser::parse_config_parts(&xml) {
            Ok(parts) => parts,
            Err(error) => {
                log::debug!("interface font directories: {}: {error}", path.display());
                return;
            }
        };
        for part in parts {
            use fontconfig_parser::{ConfigPart, DirPrefix};
            match part {
                ConfigPart::Dir(dir) => self.dirs.push(dir.calculate_path(path)),
                ConfigPart::ResetDirs => self.dirs.clear(),
                ConfigPart::Include(mut include) => {
                    // The dependency's default include prefix hardcodes /etc/fonts.
                    // Resolve relative to this file, including nested and FONTCONFIG_PATH configs.
                    if include.prefix == DirPrefix::Default {
                        include.prefix = DirPrefix::Relative;
                    }
                    self.include(&include.calculate_path(path), depth + 1);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn config_path() -> PathBuf {
    let file = std::env::var_os("FONTCONFIG_FILE").map_or_else(|| PathBuf::from("fonts.conf"), PathBuf::from);
    if file.is_absolute() {
        return file;
    }
    let dir =
        std::env::var_os("FONTCONFIG_PATH").and_then(|paths| std::env::split_paths(&paths).next()).unwrap_or_else(|| PathBuf::from("/etc/fonts"));
    dir.join(file)
}

pub(super) fn font_files(config_path: &Path) -> Vec<PathBuf> {
    // Use the dependency's XML parser, but own include resolution and directory filtering.
    // Missing or malformed configuration must not prevent the ordinary fallback paths.
    let mut config = Directories::default();
    config.include(config_path, 0);
    let mut pending: Vec<_> = config.dirs;
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        let Ok(canonical) = dir.canonicalize() else { continue };
        if !seen.insert(canonical) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            // Follow links to fonts and directories, but visit each directory only once.
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "ttf" || ext == "ttc") && path.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixtures contain only configuration and dummy files, never copied system fonts.
    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("pdfcraft-fontconfig-{}-{n}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn config(&self, name: &str, body: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, format!("<fontconfig>{body}</fontconfig>")).unwrap();
            path
        }

        fn isolated(&self, test: &str) {
            // Environment selection is process-global: never mutate it in a parallel harness.
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &format!("platform::system_fonts::fontconfig::tests::{test}"), "--nocapture"])
                .env("FONTCONFIG_PATH", &self.0)
                .env("FONTCONFIG_FILE", "fonts.conf")
                .env("PDFCRAFT_FONTCONFIG_TEST_ROOT", &self.0)
                .output()
                .unwrap();
            assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }

        fn font(&self) -> PathBuf {
            let dir = self.0.join("fonts");
            std::fs::create_dir(&dir).unwrap();
            let font = dir.join("DejaVuSans.ttf");
            std::fs::write(&font, b"dummy font for directory discovery").unwrap();
            font
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn relative_includes_follow_each_including_config_under_fontconfig_path() {
        if let Some(root) = std::env::var_os("PDFCRAFT_FONTCONFIG_TEST_ROOT") {
            let root = PathBuf::from(root);
            assert_eq!(config_path(), root.join("fonts.conf"));
            assert_eq!(font_files(&config_path()), vec![root.join("fonts/DejaVuSans.ttf")]);
            return;
        }
        let fixture = Fixture::new();
        fixture.font();
        std::fs::create_dir(fixture.0.join("conf.d")).unwrap();
        std::fs::create_dir(fixture.0.join("nested")).unwrap();
        fixture.config("fonts.conf", "<include>conf.d</include>");
        fixture.config("conf.d/10-fonts.conf", "<include>../nested/next.conf</include>");
        fixture.config("nested/next.conf", &format!("<dir>{}</dir>", fixture.0.join("fonts").display()));
        fixture.isolated("relative_includes_follow_each_including_config_under_fontconfig_path");
    }

    #[test]
    fn included_directories_ignore_disabled_backup_and_non_numbered_files() {
        if let Some(root) = std::env::var_os("PDFCRAFT_FONTCONFIG_TEST_ROOT") {
            let root = PathBuf::from(root);
            assert_eq!(font_files(&config_path()), vec![root.join("fonts/DejaVuSans.ttf")]);
            return;
        }
        for name in ["99-reset.conf.disabled", "99-reset.conf.bak", "reset.conf"] {
            let fixture = Fixture::new();
            fixture.font();
            std::fs::create_dir(fixture.0.join("conf.d")).unwrap();
            fixture.config("fonts.conf", &format!("<include>{}</include>", fixture.0.join("conf.d").display()));
            fixture.config("conf.d/10-fonts.conf", &format!("<dir>{}</dir>", fixture.0.join("fonts").display()));
            fixture.config(&format!("conf.d/{name}"), "<reset-dirs/>");
            fixture.isolated("included_directories_ignore_disabled_backup_and_non_numbered_files");
        }
    }

    #[test]
    fn numbered_configs_keep_lexical_reset_order_and_include_cycles_terminate() {
        let fixture = Fixture::new();
        let font = fixture.font();
        std::fs::create_dir(fixture.0.join("conf.d")).unwrap();
        let config = fixture.config("fonts.conf", "<include>conf.d</include>");
        fixture.config("conf.d/10-reset.conf", "<reset-dirs/>");
        let external = fixture.config("external.conf", &format!("<dir>{}</dir><include>../fonts.conf</include>", fixture.0.join("fonts").display()));
        std::os::unix::fs::symlink(external, fixture.0.join("conf.d/20-fonts.conf")).unwrap();
        assert_eq!(font_files(&config), vec![font]);
        fixture.config("conf.d/30-reset.conf", "<reset-dirs/>");
        assert!(font_files(&config).is_empty());
    }

    #[test]
    fn oversized_configs_are_skipped_without_losing_other_includes() {
        let fixture = Fixture::new();
        let font = fixture.font();
        std::fs::create_dir(fixture.0.join("conf.d")).unwrap();
        let config = fixture.config("fonts.conf", "<include>conf.d</include>");
        std::fs::write(fixture.0.join("conf.d/10-large.conf"), vec![b' '; (MAX_CONFIG_BYTES + 1) as usize]).unwrap();
        fixture.config("conf.d/20-fonts.conf", &format!("<dir>{}</dir>", fixture.0.join("fonts").display()));
        assert_eq!(font_files(&config), vec![font]);
    }

    #[test]
    fn deep_include_chains_are_bounded() {
        let fixture = Fixture::new();
        fixture.font();
        for depth in 0..=MAX_DEPTH + 1 {
            let body = if depth > MAX_DEPTH {
                format!("<dir>{}</dir>", fixture.0.join("fonts").display())
            } else {
                format!("<include>depth-{}.conf</include>", depth + 1)
            };
            fixture.config(&format!("depth-{depth}.conf"), &body);
        }
        assert!(font_files(&fixture.0.join("depth-0.conf")).is_empty());
    }

    #[test]
    fn wide_include_directories_are_read_whole() {
        // (item 76: a config past the 256th was not read, so a font it named was never found)
        let fixture = Fixture::new();
        fixture.font();
        std::fs::create_dir(fixture.0.join("conf.d")).unwrap();
        let config = fixture.config("fonts.conf", "<include>conf.d</include>");
        for n in 0..300 {
            fixture.config(&format!("conf.d/{n:04}-empty.conf"), "");
        }
        fixture.config("conf.d/9999-fonts.conf", &format!("<dir>{}</dir>", fixture.0.join("fonts").display()));
        assert!(!font_files(&config).is_empty());
    }

    #[test]
    fn included_configuration_finds_fonts_outside_standard_directories() {
        let fixture = Fixture::new();
        let fonts = fixture.0.join("nix-store-font/share/fonts/truetype");
        std::fs::create_dir_all(&fonts).unwrap();
        let font = fonts.join("DejaVuSans.ttf");
        std::fs::write(&font, b"not parsed during discovery").unwrap();
        std::fs::write(fonts.join("README.txt"), b"not a font").unwrap();
        let included = fixture.config("nixos.conf", &format!("<dir>{}</dir>", fixture.0.join("nix-store-font").display()));
        let config = fixture.config("fonts.conf", &format!("<include>{}</include>", included.display()));
        assert_eq!(font_files(&config), vec![font]);
    }

    #[test]
    fn missing_and_malformed_configuration_are_skipped() {
        let fixture = Fixture::new();
        assert!(font_files(&fixture.0.join("missing.conf")).is_empty());
        let path = fixture.0.join("broken.conf");
        std::fs::write(&path, "<fontconfig><dir>").unwrap();
        assert!(font_files(&path).is_empty());
    }

    #[test]
    fn symlinked_fonts_are_found_and_directory_cycles_terminate() {
        let fixture = Fixture::new();
        let fonts = fixture.0.join("fonts");
        std::fs::create_dir(&fonts).unwrap();
        let original = fixture.0.join("original.ttf");
        std::fs::write(&original, b"dummy").unwrap();
        let linked = fonts.join("DejaVuSans.ttf");
        std::os::unix::fs::symlink(&original, &linked).unwrap();
        std::os::unix::fs::symlink(&fonts, fonts.join("loop")).unwrap();
        std::os::unix::fs::symlink(fixture.0.join("missing.ttf"), fonts.join("broken.ttf")).unwrap();
        let config = fixture.config("fonts.conf", &format!("<dir>{}</dir><dir>{}</dir>", fonts.display(), fonts.display()));
        assert_eq!(font_files(&config), vec![linked]);
    }

    #[test]
    fn deeply_nested_directories_are_read_to_the_bottom() {
        // (item 76: a font more than 16 folders down was never found; the walk visits each folder once, so it ends on any tree)
        let fixture = Fixture::new();
        let mut dir = fixture.0.join("fonts");
        std::fs::create_dir(&dir).unwrap();
        let shallow = dir.join("DejaVuSans.ttf");
        std::fs::write(&shallow, b"dummy").unwrap();
        for _ in 0..MAX_DEPTH + 1 {
            dir.push("nested");
            std::fs::create_dir(&dir).unwrap();
        }
        let deep = dir.join("DejaVuSans.ttf");
        std::fs::write(&deep, b"dummy").unwrap();
        let config = fixture.config("fonts.conf", &format!("<dir>{}</dir>", fixture.0.join("fonts").display()));
        let mut want = vec![shallow, deep];
        want.sort();
        assert_eq!(font_files(&config), want);
    }
}
