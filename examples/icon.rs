//! Regenerate the Windows icon with cargo run --release --example icon.
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
fn main() -> anyhow::Result<()> {
    let palm = include_str!("../assets/icons/tree-palm.svg").replace("currentColor", "#fafafa");
    let art = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">
          <rect width="32" height="32" rx="8" fill="#171717"/>
          <rect x=".25" y=".25" width="31.5" height="31.5" rx="7.75" fill="none" stroke="#fff" stroke-opacity=".24" stroke-width=".5"/>
          <g transform="translate(4 4)">{palm}</g>
        </svg>"##
    );
    let tree = usvg::Tree::from_str(&art, &usvg::Options::default())?;
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut header = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut images = Vec::new();
    for n in sizes {
        let mut pixmap = Pixmap::new(n, n).unwrap();
        let scale = n as f32 / tree.size().width();
        resvg::render(
            &tree,
            Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let bytes = pixmap.encode_png()?;
        header.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        header.extend((bytes.len() as u32).to_le_bytes());
        let offset = 6 + 16 * sizes.len() + images.len();
        header.extend((offset as u32).to_le_bytes());
        images.extend(bytes);
    }
    header.extend(images);
    std::fs::write("assets/tree.ico", header)?;
    Ok(())
}
