use crate::render::COLOR;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, Copy)]
pub struct Settings {
    pub font_pt: f64,
    pub gamma: f64,
    pub phosphor: usize,
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/trm/config"))
}

fn read() -> Option<String> {
    let path = path()?;
    if !path.symlink_metadata().ok()?.is_file() { return None }
    let mut conf = String::new();
    fs::File::open(path).ok()?.take(4096).read_to_string(&mut conf).ok()?;
    Some(conf)
}

fn setting(conf: &str, key: &str) -> Option<f64> {
    conf.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        if k != key { return None }
        v.trim().parse::<f64>().ok().filter(|n| n.is_finite())
    })
}

impl Settings {
    pub const DEFAULT_FONT_PT: f64 = 13.0;

    pub fn font_size(pt: f64) -> f64 { pt.clamp(5.0, 72.0) }
    pub fn brightness(gamma: f64) -> f64 { gamma.clamp(0.1, 1.0) }

    pub fn load() -> Self {
        let conf = read().unwrap_or_default();
        let value = |key: &str, default| {
            std::env::var(format!("TRM_{}", key.to_ascii_uppercase())).ok()
                .and_then(|s| s.parse::<f64>().ok()).filter(|n| n.is_finite())
                .or_else(|| setting(&conf, key)).unwrap_or(default)
        };
        Self {
            font_pt: Self::font_size(value("font_pt", Self::DEFAULT_FONT_PT)),
            gamma: Self::brightness(value("gamma", 0.45)),
            phosphor: (value("phosphor", 0.0) as usize).min(COLOR),
        }
    }

    pub fn inherit(self, cmd: &mut Command) {
        cmd.env("TRM_FONT_PT", self.font_pt.to_string())
            .env("TRM_GAMMA", self.gamma.to_string())
            .env("TRM_PHOSPHOR", self.phosphor.to_string());
    }

    pub fn save(self) {
        let Some(p) = path() else { return };
        let Some(dir) = p.parent() else { return };
        if fs::create_dir_all(dir).is_err() { return }
        let tmp = dir.join(format!(".config.{}", std::process::id()));
        if let Ok(mut f) = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&tmp) {
            if writeln!(f, "font_pt={}\ngamma={}\nphosphor={}", self.font_pt, self.gamma, self.phosphor).is_ok()
                && fs::rename(&tmp, p).is_ok() { return }
            let _ = fs::remove_file(tmp);
        }
    }
}

#[test]
fn settings_parse() {
    let conf = "font_pt=14.5\ngamma=0.5\njunk\nfont_ptx=9\n";
    assert_eq!(setting(conf, "font_pt"), Some(14.5));
    assert_eq!(setting(conf, "gamma"), Some(0.5));
    assert_eq!(setting(conf, "missing"), None);
    for value in ["abc", "inf", "NaN", "1e9999"] {
        assert_eq!(setting(&format!("font_pt={value}"), "font_pt"), None);
    }
    assert_eq!(Settings::font_size(1e100), 72.0);
}
