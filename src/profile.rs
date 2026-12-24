//! The person's own picture. It is copied next to the library and never leaves the computer.

use crate::util::MayFail;
use eframe::egui::ColorImage;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::path::Path;
use std::time::{Duration, Instant};

const FILE: &str = "profile.png";
const SIZE: u32 = 384;

/// Colours for the circle when there is no picture.
pub const TINTS: [[u8; 3]; 8] = [
    [0x00, 0x79, 0x6b],
    [0x19, 0x67, 0xd2],
    [0x7b, 0x1f, 0xa2],
    [0xc2, 0x18, 0x5b],
    [0xd9, 0x30, 0x25],
    [0xe6, 0x51, 0x00],
    [0x68, 0x9f, 0x38],
    [0x5d, 0x40, 0x37],
];

fn texture(img: &DynamicImage) -> ColorImage {
    let rgba = img.to_rgba8();
    ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    )
}

pub fn load(dir: &Path) -> Option<ColorImage> {
    image::open(dir.join(FILE)).ok().map(|i| texture(&i))
}

/// Cuts the middle square out of a picture, keeps a small copy and returns it.
pub fn import(from: &Path, dir: &Path) -> Result<ColorImage, String> {
    let bad = |_| "That file isn't a picture this app can read. Try a JPG or PNG.".to_string();
    let mut decoder = ImageReader::open(from)
        .map_err(|e| format!("That file couldn't be opened: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("That file couldn't be read: {e}"))?
        .into_decoder()
        .map_err(bad)?;
    // Phone photos are often stored sideways with a note saying so.
    let turn = decoder.orientation();
    let mut img = DynamicImage::from_decoder(decoder).map_err(bad)?;
    if let Ok(turn) = turn {
        img.apply_orientation(turn);
    }
    let (w, h) = (img.width(), img.height());
    let side = w.min(h);
    let img = img
        .crop_imm((w - side) / 2, (h - side) / 2, side, side)
        .resize_exact(SIZE, SIZE, image::imageops::FilterType::Lanczos3);
    let failed = |e: String| format!("The picture couldn't be saved: {e}");
    crate::lock::private_folder(dir).map_err(|e| failed(e.to_string()))?;
    let temp = dir.join("profile-new.png");
    img.save(&temp).map_err(|e| failed(e.to_string()))?;
    std::fs::rename(&temp, dir.join(FILE)).map_err(|e| failed(e.to_string()))?;
    Ok(texture(&img))
}

/// Opens the system's file window. An empty error means the person changed their mind.
pub fn choose(dir: &Path) -> Result<ColorImage, String> {
    let asked = Instant::now();
    let picked = rfd::FileDialog::new()
        .set_title("Choose a profile picture")
        .add_filter(
            "Pictures",
            &["png", "jpg", "jpeg", "webp", "gif", "PNG", "JPG", "JPEG"],
        )
        .pick_file();
    match picked {
        Some(p) => import(&p, dir),
        // Nobody closes a window this fast: it never opened.
        None if asked.elapsed() < Duration::from_millis(300) => {
            Err("The file window couldn't open on this desktop.".into())
        }
        None => Err(String::new()),
    }
}

/// Goes back to the letter. Earlier versions kept the old picture aside, though nothing used it.
pub fn clear(dir: &Path) {
    for name in [FILE, "profile-previous.png"] {
        std::fs::remove_file(dir.join(name)).may_fail(
            "mostly there was none; one that can't be deleted is there again at the next start",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_that_was_taken_away_is_gone() {
        let dir = std::env::temp_dir().join(format!("hometube-gone-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [FILE, "profile-previous.png"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        clear(&dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn takes_the_middle_square() {
        let dir = std::env::temp_dir().join(format!("hometube-face-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        // Red sides around a blue middle.
        let img = image::RgbImage::from_fn(300, 100, |x, _| {
            image::Rgb(if (100..200).contains(&x) {
                [0, 0, 255]
            } else {
                [255, 0, 0]
            })
        });
        let file = dir.join("wide.png");
        img.save(&file).unwrap();
        import(&file, &dir).unwrap();
        let back = image::open(dir.join(FILE)).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (SIZE, SIZE));
        assert_eq!(back.get_pixel(20, 190).0, [0, 0, 255]);
        assert!(load(&dir).is_some());
        std::fs::write(&file, "not a picture").unwrap();
        assert!(import(&file, &dir).is_err());
    }
}
