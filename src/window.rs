//! Remembers the window's size between runs (one small file next to the profiles).

use crate::util::MayFail;
use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "window.json";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    /// Size in the desktop's own units (before the app's interface size is applied).
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub maximized: bool,
}

impl Geometry {
    fn sane(self) -> Option<Self> {
        let ok = |v: f32, lo: f32| v.is_finite() && (lo..=16384.0).contains(&v);
        (ok(self.w, 560.0) && ok(self.h, 420.0)).then_some(self)
    }
}

pub fn load(dir: &Path) -> Option<Geometry> {
    let bytes = std::fs::read(dir.join(FILE)).ok()?;
    serde_json::from_slice::<Geometry>(&bytes).ok()?.sane()
}

pub fn save(dir: &Path, g: Geometry) {
    let Some(g) = g.sane() else { return };
    if load(dir) == Some(g) {
        return;
    }
    if let Ok(text) = serde_json::to_vec(&g) {
        std::fs::create_dir_all(dir).may_fail("writing then fails as well");
        std::fs::write(dir.join(FILE), text).may_fail("the window only opens in its usual size");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_sane_sizes_and_refuses_odd_ones() {
        let dir = std::env::temp_dir().join(format!("hometube-window-{}", std::process::id()));
        let g = Geometry {
            w: 1200.0,
            h: 800.0,
            maximized: true,
        };
        save(&dir, g);
        assert_eq!(load(&dir), Some(g));
        std::fs::write(dir.join(FILE), br#"{"w":5,"h":99999}"#).unwrap();
        assert_eq!(load(&dir), None);
        std::fs::write(dir.join(FILE), b"not json").unwrap();
        assert_eq!(load(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
