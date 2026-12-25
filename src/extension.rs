//! The browser extension, which is inside the app: saving it needs no connection.

use std::path::{Path, PathBuf};

pub const FILE: &str = "ht-redirect.xpi";

/// `extension/` as Mozilla signed it. Firefox keeps only extensions with that signature.
const SIGNED: &[u8] = include_bytes!("../assets/ht-redirect.xpi");

/// Puts the extension into this folder and says where it is.
pub fn save(folder: &Path) -> Result<PathBuf, String> {
    let path = folder.join(FILE);
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(&path, SIGNED))
        .map_err(|e| format!("The extension couldn't be saved: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The checksum that a zip file has of each file in it.
    fn sum(bytes: &[u8]) -> [u8; 4] {
        let step = |crc: u32, _| (crc >> 1) ^ (0xEDB8_8320 * (crc & 1));
        let all = |crc: u32, b: &u8| (0..8).fold(crc ^ u32::from(*b), step);
        (!bytes.iter().fold(!0, all)).to_le_bytes()
    }

    #[test]
    fn the_signed_extension_is_the_one_in_the_folder() {
        for (name, code) in [
            ("background.js", include_str!("../extension/background.js")),
            ("catch.js", include_str!("../extension/catch.js")),
            ("links.js", include_str!("../extension/links.js")),
            ("options.html", include_str!("../extension/options.html")),
            ("options.js", include_str!("../extension/options.js")),
        ] {
            // The list at the end of a zip file: the name is 46 bytes in, the checksum 16.
            let entry = SIGNED
                .windows(46 + name.len())
                .find(|w| w.starts_with(b"PK\x01\x02") && w.ends_with(name.as_bytes()));
            let entry = entry.unwrap_or_else(|| panic!("{name} isn't in the signed one"));
            // Git may give the files Windows' line ends.
            let code = code.replace('\r', "");
            assert_eq!(
                entry[16..20],
                sum(code.as_bytes()),
                "{name} was changed: have Mozilla sign it again, and replace assets/{FILE}"
            );
        }
    }
}
