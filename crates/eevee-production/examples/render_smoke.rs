use std::path::{Path, PathBuf};

use eevee_actions::AssetRecord;
use eevee_production::{AssetCatalog, BasicVideoRenderer, ReferenceDesignPlan, ReferenceScenePlan};
use image::{ImageBuffer, Rgba};
use tempfile::TempDir;

fn main() {
    let output = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/eevee-production-smoke.mp4"));
    let assets = TempDir::new().expect("create smoke-test asset directory");
    let bear = assets.path().join("bear-normal.png");
    let star = assets.path().join("star.png");
    write_png(&bear, 420, 620, [177, 112, 71, 255]);
    write_png(&star, 320, 320, [255, 207, 42, 255]);

    let catalog = AssetCatalog {
        assets: vec![
            record(&bear, "bear-normal.png", &["bear", "normal"]),
            record(&star, "star.png", &["stock", "space", "star"]),
        ],
    };
    let lines = [
        "Have you ever looked up at the night sky?",
        "And wondered why we see stars?",
        "Stars are always there.",
        "But Earth spins around.",
        "The Sun's light is too bright to see them.",
        "When it's dark, we see the stars!",
    ];
    let timeline = ReferenceDesignPlan {
        title: "Why stars shine".into(),
        scenes: lines
            .into_iter()
            .enumerate()
            .map(|(index, line)| ReferenceScenePlan {
                voiceover: line.into(),
                primary_text: line.into(),
                secondary_text: (index == 5).then(|| "Pretty cool, right?".into()),
                bear_pose_asset: "bear-normal.png".into(),
                stock_assets: if matches!(index, 2 | 5) {
                    vec!["star.png".into()]
                } else {
                    Vec::new()
                },
            })
            .collect(),
        narration_path: None,
    }
    .compile()
    .expect("compile fixed reference design");
    let receipt = BasicVideoRenderer::default()
        .render(&timeline, &catalog, &output)
        .expect("render deterministic smoke video");
    println!(
        "{}",
        serde_json::to_string_pretty(&receipt).expect("serialize receipt")
    );
}

fn write_png(path: &Path, width: u32, height: u32, color: [u8; 4]) {
    ImageBuffer::from_pixel(width, height, Rgba(color))
        .save(path)
        .expect("write smoke-test PNG");
}

fn record(path: &Path, filename: &str, tags: &[&str]) -> AssetRecord {
    let (width, height) = image::image_dimensions(path).expect("read PNG dimensions");
    AssetRecord {
        filename: filename.into(),
        source: "local deterministic smoke fixture".into(),
        creator: Some("Eevee test suite".into()),
        license: "test fixture".into(),
        allowed_usage: "local verification only".into(),
        tags: tags.iter().map(|tag| (*tag).into()).collect(),
        approval_status: "approved".into(),
        local_file_path: path.to_string_lossy().into_owned(),
        width,
        height,
    }
}
