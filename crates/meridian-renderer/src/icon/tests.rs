mod cache;
mod render;

use super::*;

fn at_one(pixels: (u32, u32)) -> Drawing {
    Drawing {
        pixels,
        logical: pixels.0.max(pixels.1),
        scale: 1,
    }
}

fn svg(body: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let file = std::env::temp_dir().join(format!(
        "meridian-icon-{}-{}.svg",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(
        &file,
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">{body}</svg>"#
        ),
    )
    .expect("an icon written");
    file
}
