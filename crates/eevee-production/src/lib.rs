//! Deterministic, non-generative production tools for Luna.
//!
//! # NOT LINKED BY ANYTHING
//!
//! This crate is a workspace member, so it compiles on every build, and no
//! other crate declares it as a dependency — `rg` across every `Cargo.toml`
//! finds no dependents. Nothing in the shipped app calls into it.
//!
//! Video for the RankForge pipeline is produced by the external `rankforge`
//! runtime, driven from `apps/desktop/src/lib.rs`; the compositing here is a
//! separate, earlier answer to the same problem.
//!
//! Left in place rather than deleted because the code is complete and the
//! decision to keep or drop it is the owner's. It is documented here so that
//! nobody — including Eevee's own debugging specialist, which reads this
//! tree — concludes from its presence that it is what renders his Shorts.
//!
//! This crate deliberately knows nothing about image or video generation APIs.
//! It indexes owner-approved local assets and renders simple vertical videos by
//! compositing those assets with captions through a local FFmpeg process.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use eevee_actions::AssetRecord;
use image::{ImageBuffer, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use thiserror::Error;

const DEFAULT_WIDTH: u32 = 1080;
const DEFAULT_HEIGHT: u32 = 1920;
const DEFAULT_FPS: u16 = 30;

#[derive(Debug, Error)]
pub enum ProductionError {
    #[error("asset catalog is invalid: {0}")]
    InvalidCatalog(String),
    #[error("timeline is invalid: {0}")]
    InvalidTimeline(String),
    #[error("required approved asset '{0}' was not found")]
    MissingAsset(String),
    #[error("asset '{0}' is not approved for use")]
    UnapprovedAsset(String),
    #[error("asset '{0}' has no usable license or allowed-usage record")]
    UnlicensedAsset(String),
    #[error("asset file does not exist: {0}")]
    MissingFile(PathBuf),
    #[error("FFmpeg is unavailable at {0}")]
    MissingFfmpeg(PathBuf),
    #[error("FFmpeg failed: {0}")]
    Ffmpeg(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("asset import is invalid: {0}")]
    InvalidImport(String),
    #[error("asset content already exists in the library as '{0}'")]
    DuplicateAsset(String),
    #[error("bear pose '{0}' must contain transparent pixels")]
    BearPoseNotTransparent(String),
    #[error("no edge-connected white background was found in '{0}'")]
    WhiteBackgroundNotFound(PathBuf),
}

const LIBRARY_MANIFEST: &str = "library.json";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    BearPose,
    StockIllustration,
    Overlay,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
}

impl ApprovalStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedAsset {
    pub id: String,
    pub sha256: String,
    pub kind: AssetKind,
    pub pose: Option<String>,
    pub imported_at_unix_ms: u128,
    pub record: AssetRecord,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImportAssetRequest {
    pub display_filename: String,
    pub kind: AssetKind,
    pub pose: Option<String>,
    pub source: String,
    pub creator: Option<String>,
    pub license: String,
    pub allowed_usage: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct AssetLibraryManifest {
    version: u16,
    assets: Vec<ManagedAsset>,
}

/// A local, provenance-preserving library of existing PNG assets.
///
/// Import never generates or edits artwork. Every new file begins pending and
/// cannot reach Luna's render catalog until a person explicitly approves it.
pub struct ManagedAssetLibrary {
    root: PathBuf,
    manifest: AssetLibraryManifest,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WhiteBackgroundOptions {
    /// Minimum red, green, and blue channel value considered white.
    pub minimum_channel: u8,
    /// Maximum difference between the brightest and darkest channel.
    pub maximum_chroma: u8,
}

impl Default for WhiteBackgroundOptions {
    fn default() -> Self {
        Self {
            minimum_channel: 242,
            maximum_chroma: 16,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BackgroundRemovalReceipt {
    pub source_path: PathBuf,
    pub output_path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub pixels_made_transparent: u64,
    pub generative_services_used: Vec<String>,
}

/// Removes only near-white pixels connected to the outer image boundary.
///
/// This deliberately avoids generative fill and does not erase enclosed white
/// details such as eyes, shirt artwork, or highlights inside the bear.
pub fn remove_edge_connected_white_background(
    source_path: impl AsRef<Path>,
    output_path: impl AsRef<Path>,
    options: WhiteBackgroundOptions,
) -> Result<BackgroundRemovalReceipt, ProductionError> {
    let source_path = source_path.as_ref();
    let output_path = output_path.as_ref();
    if !source_path.is_file() {
        return Err(ProductionError::MissingFile(source_path.to_path_buf()));
    }
    let mut image = image::open(source_path)?.to_rgba8();
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err(ProductionError::InvalidImport(
            "source image has no pixels".into(),
        ));
    }
    let pixel_count = u64::from(width) * u64::from(height);
    let mut visited = vec![
        false;
        usize::try_from(pixel_count).map_err(|_| {
            ProductionError::InvalidImport("source image is too large to process".into())
        })?
    ];
    let mut queue = VecDeque::new();
    for x in 0..width {
        queue.push_back((x, 0));
        if height > 1 {
            queue.push_back((x, height - 1));
        }
    }
    for y in 0..height {
        queue.push_back((0, y));
        if width > 1 {
            queue.push_back((width - 1, y));
        }
    }
    let mut removed = 0_u64;
    while let Some((x, y)) = queue.pop_front() {
        let index = usize::try_from(u64::from(y) * u64::from(width) + u64::from(x))
            .expect("pixel index is bounded by the allocated visited map");
        if visited[index] {
            continue;
        }
        visited[index] = true;
        let pixel = *image.get_pixel(x, y);
        if !is_near_white(pixel, options) {
            continue;
        }
        if pixel.0[3] != 0 {
            image.get_pixel_mut(x, y).0[3] = 0;
            removed += 1;
        }
        if x > 0 {
            queue.push_back((x - 1, y));
        }
        if x + 1 < width {
            queue.push_back((x + 1, y));
        }
        if y > 0 {
            queue.push_back((x, y - 1));
        }
        if y + 1 < height {
            queue.push_back((x, y + 1));
        }
    }
    if removed == 0 {
        return Err(ProductionError::WhiteBackgroundNotFound(
            source_path.to_path_buf(),
        ));
    }
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    image.save_with_format(output_path, image::ImageFormat::Png)?;
    Ok(BackgroundRemovalReceipt {
        source_path: source_path.to_path_buf(),
        output_path: output_path.to_path_buf(),
        width,
        height,
        pixels_made_transparent: removed,
        generative_services_used: Vec::new(),
    })
}

fn is_near_white(pixel: Rgba<u8>, options: WhiteBackgroundOptions) -> bool {
    if pixel.0[3] == 0 {
        return true;
    }
    let [red, green, blue, _] = pixel.0;
    let minimum = red.min(green).min(blue);
    let maximum = red.max(green).max(blue);
    minimum >= options.minimum_channel && maximum.saturating_sub(minimum) <= options.maximum_chroma
}

impl ManagedAssetLibrary {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, ProductionError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("files"))?;
        let manifest_path = root.join(LIBRARY_MANIFEST);
        let manifest = if manifest_path.is_file() {
            serde_json::from_slice(&fs::read(&manifest_path)?)?
        } else {
            AssetLibraryManifest {
                version: 1,
                assets: Vec::new(),
            }
        };
        if manifest.version != 1 {
            return Err(ProductionError::InvalidCatalog(format!(
                "unsupported asset library version {}",
                manifest.version
            )));
        }
        let library = Self { root, manifest };
        library.catalog_all().validate()?;
        Ok(library)
    }

    pub fn assets(&self) -> &[ManagedAsset] {
        &self.manifest.assets
    }

    pub fn import_png(
        &mut self,
        source_path: impl AsRef<Path>,
        request: ImportAssetRequest,
    ) -> Result<&ManagedAsset, ProductionError> {
        validate_import_request(&request)?;
        let source_path = source_path.as_ref();
        if !source_path.is_file() {
            return Err(ProductionError::MissingFile(source_path.to_path_buf()));
        }
        if source_path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            != Some("png".into())
        {
            return Err(ProductionError::InvalidImport(
                "only existing PNG artwork may be imported".into(),
            ));
        }
        let bytes = fs::read(source_path)?;
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        if let Some(existing) = self
            .manifest
            .assets
            .iter()
            .find(|asset| asset.sha256 == sha256)
        {
            return Err(ProductionError::DuplicateAsset(
                existing.record.filename.clone(),
            ));
        }
        let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)?;
        if request.kind == AssetKind::BearPose
            && !decoded.to_rgba8().pixels().any(|pixel| pixel.0[3] < 255)
        {
            return Err(ProductionError::BearPoseNotTransparent(
                request.display_filename,
            ));
        }
        let filename = safe_png_filename(&request.display_filename)?;
        if self
            .manifest
            .assets
            .iter()
            .any(|asset| asset.record.filename.eq_ignore_ascii_case(&filename))
        {
            return Err(ProductionError::InvalidImport(format!(
                "filename '{filename}' is already in use"
            )));
        }
        let stored_path = self.root.join("files").join(format!("{sha256}.png"));
        fs::write(&stored_path, bytes)?;
        let id = sha256[..16].to_string();
        let mut tags = request
            .tags
            .into_iter()
            .map(|tag| tag.trim().to_ascii_lowercase())
            .filter(|tag| !tag.is_empty())
            .collect::<BTreeSet<_>>();
        match request.kind {
            AssetKind::BearPose => {
                tags.insert("bear".into());
                tags.insert("presenter".into());
            }
            AssetKind::StockIllustration => {
                tags.insert("stock".into());
            }
            AssetKind::Overlay => {
                tags.insert("overlay".into());
            }
        }
        if let Some(pose) = &request.pose {
            tags.insert(pose.trim().to_ascii_lowercase());
        }
        let asset = ManagedAsset {
            id,
            sha256,
            kind: request.kind,
            pose: request.pose.map(|pose| pose.trim().to_ascii_lowercase()),
            imported_at_unix_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            record: AssetRecord {
                filename,
                source: request.source.trim().into(),
                creator: request.creator,
                license: request.license.trim().into(),
                allowed_usage: request.allowed_usage.trim().into(),
                tags: tags.into_iter().collect(),
                approval_status: ApprovalStatus::Pending.as_str().into(),
                local_file_path: stored_path.to_string_lossy().into_owned(),
                width: decoded.width(),
                height: decoded.height(),
            },
        };
        self.manifest.assets.push(asset);
        self.save()?;
        Ok(self
            .manifest
            .assets
            .last()
            .expect("asset was just inserted"))
    }

    pub fn set_approval(
        &mut self,
        asset_id: &str,
        status: ApprovalStatus,
    ) -> Result<(), ProductionError> {
        let asset = self
            .manifest
            .assets
            .iter_mut()
            .find(|asset| asset.id == asset_id)
            .ok_or_else(|| ProductionError::MissingAsset(asset_id.into()))?;
        asset.record.approval_status = status.as_str().into();
        self.save()
    }

    pub fn approved_catalog(&self) -> Result<AssetCatalog, ProductionError> {
        let catalog = AssetCatalog {
            assets: self
                .manifest
                .assets
                .iter()
                .filter(|asset| asset.record.approval_status == "approved")
                .map(|asset| asset.record.clone())
                .collect(),
        };
        catalog.validate()?;
        Ok(catalog)
    }

    fn catalog_all(&self) -> AssetCatalog {
        AssetCatalog {
            assets: self
                .manifest
                .assets
                .iter()
                .map(|asset| asset.record.clone())
                .collect(),
        }
    }

    fn save(&self) -> Result<(), ProductionError> {
        let manifest_path = self.root.join(LIBRARY_MANIFEST);
        let temporary = self.root.join("library.json.tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(&self.manifest)?)?;
        fs::rename(temporary, manifest_path)?;
        Ok(())
    }
}

fn validate_import_request(request: &ImportAssetRequest) -> Result<(), ProductionError> {
    for (name, value) in [
        ("display filename", request.display_filename.as_str()),
        ("source", request.source.as_str()),
        ("license", request.license.as_str()),
        ("allowed usage", request.allowed_usage.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(ProductionError::InvalidImport(format!(
                "{name} is required"
            )));
        }
    }
    if request.kind == AssetKind::BearPose
        && request
            .pose
            .as_deref()
            .is_none_or(|pose| pose.trim().is_empty())
    {
        return Err(ProductionError::InvalidImport(
            "bear poses require an explicit pose name".into(),
        ));
    }
    Ok(())
}

fn safe_png_filename(value: &str) -> Result<String, ProductionError> {
    let filename = Path::new(value)
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| ProductionError::InvalidImport("filename is invalid".into()))?;
    if filename != value.trim()
        || Path::new(filename)
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            != Some("png".into())
    {
        return Err(ProductionError::InvalidImport(
            "display filename must be a plain .png filename".into(),
        ));
    }
    Ok(filename.into())
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssetCatalog {
    pub assets: Vec<AssetRecord>,
}

impl AssetCatalog {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ProductionError> {
        let catalog: Self = serde_json::from_slice(&fs::read(path)?)?;
        catalog.validate()?;
        Ok(catalog)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ProductionError> {
        self.validate()?;
        if let Some(parent) = path.as_ref().parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), ProductionError> {
        let mut filenames = BTreeSet::new();
        for asset in &self.assets {
            if asset.filename.trim().is_empty() {
                return Err(ProductionError::InvalidCatalog(
                    "an asset has an empty filename".into(),
                ));
            }
            if !filenames.insert(asset.filename.to_ascii_lowercase()) {
                return Err(ProductionError::InvalidCatalog(format!(
                    "duplicate filename '{}'",
                    asset.filename
                )));
            }
            if asset.source.trim().is_empty() {
                return Err(ProductionError::InvalidCatalog(format!(
                    "'{}' has no source",
                    asset.filename
                )));
            }
            if asset.license.trim().is_empty() || asset.allowed_usage.trim().is_empty() {
                return Err(ProductionError::UnlicensedAsset(asset.filename.clone()));
            }
            let path = Path::new(&asset.local_file_path);
            if !path.is_absolute() {
                return Err(ProductionError::InvalidCatalog(format!(
                    "'{}' must use an absolute local path",
                    asset.filename
                )));
            }
            if !path.is_file() {
                return Err(ProductionError::MissingFile(path.to_path_buf()));
            }
            let dimensions = image::image_dimensions(path)?;
            if dimensions != (asset.width, asset.height) {
                return Err(ProductionError::InvalidCatalog(format!(
                    "'{}' metadata says {}x{} but the file is {}x{}",
                    asset.filename, asset.width, asset.height, dimensions.0, dimensions.1
                )));
            }
        }
        Ok(())
    }

    pub fn approved(&self, filename: &str) -> Result<&AssetRecord, ProductionError> {
        let asset = self
            .assets
            .iter()
            .find(|asset| asset.filename.eq_ignore_ascii_case(filename))
            .ok_or_else(|| ProductionError::MissingAsset(filename.into()))?;
        if asset.approval_status != "approved" {
            return Err(ProductionError::UnapprovedAsset(filename.into()));
        }
        if asset.license.trim().is_empty() || asset.allowed_usage.trim().is_empty() {
            return Err(ProductionError::UnlicensedAsset(filename.into()));
        }
        Ok(asset)
    }

    pub fn search_approved<'a>(&'a self, tags: &[&str]) -> Vec<&'a AssetRecord> {
        let wanted = tags
            .iter()
            .map(|tag| tag.to_ascii_lowercase())
            .collect::<BTreeSet<_>>();
        self.assets
            .iter()
            .filter(|asset| asset.approval_status == "approved")
            .filter(|asset| {
                let available = asset
                    .tags
                    .iter()
                    .map(|tag| tag.to_ascii_lowercase())
                    .collect::<BTreeSet<_>>();
                wanted.is_subset(&available)
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionPreset {
    #[default]
    Static,
    GentleBounce,
    SlideInLeft,
    SlideInRight,
    SlowScale,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenePurpose {
    Hook,
    Intro,
    ExplanationOne,
    ExplanationTwo,
    ExplanationThree,
    Outro,
}

impl ScenePurpose {
    fn canonical_duration_ms(self) -> u32 {
        match self {
            Self::Hook | Self::Intro => 3_000,
            Self::ExplanationOne | Self::ExplanationTwo | Self::ExplanationThree => 4_000,
            Self::Outro => 2_000,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TextBlock {
    pub text: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub font_size: u16,
    pub color_hex: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneAsset {
    pub filename: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    #[serde(default)]
    pub motion: MotionPreset,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenderScene {
    pub purpose: ScenePurpose,
    pub duration_ms: u32,
    pub background_hex: String,
    /// Spoken line and accessibility transcript for this scene.
    pub caption: String,
    /// Large, deliberately simple words displayed inside the video frame.
    pub on_screen_text: Vec<TextBlock>,
    pub bear: SceneAsset,
    #[serde(default)]
    pub stock_assets: Vec<SceneAsset>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceScenePlan {
    pub voiceover: String,
    pub primary_text: String,
    pub secondary_text: Option<String>,
    pub bear_pose_asset: String,
    #[serde(default)]
    pub stock_assets: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceDesignPlan {
    pub title: String,
    pub scenes: Vec<ReferenceScenePlan>,
    pub narration_path: Option<PathBuf>,
}

impl ReferenceDesignPlan {
    /// Compiles Luna's editorial choices into the fixed reference design.
    ///
    /// Luna cannot choose timing, typography, colors, coordinates, canvas size,
    /// or scene order through this API. Those are deliberately deterministic.
    pub fn compile(self) -> Result<RenderTimeline, ProductionError> {
        const PURPOSES: [ScenePurpose; 6] = [
            ScenePurpose::Hook,
            ScenePurpose::Intro,
            ScenePurpose::ExplanationOne,
            ScenePurpose::ExplanationTwo,
            ScenePurpose::ExplanationThree,
            ScenePurpose::Outro,
        ];
        if self.title.trim().is_empty() {
            return Err(ProductionError::InvalidTimeline(
                "reference plan requires a title".into(),
            ));
        }
        if self.scenes.len() != PURPOSES.len() {
            return Err(ProductionError::InvalidTimeline(
                "reference plan requires exactly six scene decisions".into(),
            ));
        }
        let mut scenes = Vec::with_capacity(PURPOSES.len());
        for (index, (purpose, plan)) in PURPOSES.into_iter().zip(self.scenes).enumerate() {
            validate_reference_scene_plan(index, purpose, &plan)?;
            scenes.push(compile_reference_scene(purpose, plan));
        }
        Ok(RenderTimeline {
            title: self.title,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            fps: DEFAULT_FPS,
            scenes,
            narration_path: self.narration_path,
        })
    }
}

fn validate_reference_scene_plan(
    index: usize,
    purpose: ScenePurpose,
    plan: &ReferenceScenePlan,
) -> Result<(), ProductionError> {
    for (name, value) in [
        ("voiceover", plan.voiceover.as_str()),
        ("primary text", plan.primary_text.as_str()),
        ("bear pose", plan.bear_pose_asset.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(ProductionError::InvalidTimeline(format!(
                "scene {} {name} is required",
                index + 1
            )));
        }
    }
    if plan.voiceover.chars().count() > 120 || plan.primary_text.chars().count() > 100 {
        return Err(ProductionError::InvalidTimeline(format!(
            "scene {} text is too long for the reference design",
            index + 1
        )));
    }
    if plan.stock_assets.len() > 4
        || plan
            .stock_assets
            .iter()
            .any(|asset| asset.trim().is_empty())
    {
        return Err(ProductionError::InvalidTimeline(format!(
            "scene {} may use zero to four named stock assets",
            index + 1
        )));
    }
    if purpose != ScenePurpose::Outro && plan.secondary_text.is_some() {
        return Err(ProductionError::InvalidTimeline(
            "only the outro may use the blue secondary line".into(),
        ));
    }
    Ok(())
}

fn compile_reference_scene(purpose: ScenePurpose, plan: ReferenceScenePlan) -> RenderScene {
    let (bear_x, bear_y, bear_width, text_x, text_y, text_width, background, bear_motion) =
        match purpose {
            ScenePurpose::Hook => (
                20,
                850,
                580,
                500,
                280,
                520,
                "#d9efff",
                MotionPreset::GentleBounce,
            ),
            ScenePurpose::Intro => (
                20,
                850,
                580,
                500,
                300,
                520,
                "#d9efff",
                MotionPreset::SlowScale,
            ),
            ScenePurpose::ExplanationOne => {
                (0, 800, 620, 520, 500, 500, "#d9efff", MotionPreset::Static)
            }
            ScenePurpose::ExplanationTwo => (
                20,
                980,
                480,
                90,
                1_470,
                900,
                "#d9efff",
                MotionPreset::Static,
            ),
            ScenePurpose::ExplanationThree => (
                0,
                1_020,
                560,
                500,
                1_050,
                520,
                "#fff0a6",
                MotionPreset::Static,
            ),
            ScenePurpose::Outro => (
                40,
                900,
                560,
                500,
                300,
                520,
                "#d9efff",
                MotionPreset::GentleBounce,
            ),
        };
    let mut on_screen_text = vec![TextBlock {
        text: plan.primary_text,
        x: text_x,
        y: text_y,
        width: text_width,
        font_size: 76,
        color_hex: "#000000".into(),
    }];
    if let Some(secondary_text) = plan.secondary_text {
        on_screen_text.push(TextBlock {
            text: secondary_text,
            x: 500,
            y: 680,
            width: 520,
            font_size: 58,
            color_hex: "#35439b".into(),
        });
    }
    let stock_assets = plan
        .stock_assets
        .into_iter()
        .enumerate()
        .map(|(index, filename)| reference_stock_placement(purpose, index, filename))
        .collect();
    RenderScene {
        purpose,
        duration_ms: purpose.canonical_duration_ms(),
        background_hex: background.into(),
        caption: plan.voiceover,
        on_screen_text,
        bear: SceneAsset {
            filename: plan.bear_pose_asset,
            x: bear_x,
            y: bear_y,
            width: bear_width,
            motion: bear_motion,
        },
        stock_assets,
    }
}

fn reference_stock_placement(purpose: ScenePurpose, index: usize, filename: String) -> SceneAsset {
    let (x, y, width, motion) = match purpose {
        ScenePurpose::ExplanationOne | ScenePurpose::Outro => {
            let positions = [(650, 230), (840, 380), (670, 560), (880, 700)];
            let (x, y) = positions[index];
            (x, y, 120, MotionPreset::Static)
        }
        ScenePurpose::ExplanationTwo => (520, 700, 480, MotionPreset::SlideInRight),
        ScenePurpose::ExplanationThree => (650, 450, 340, MotionPreset::SlideInRight),
        ScenePurpose::Hook | ScenePurpose::Intro => (
            650 + (index as i32 * 140),
            760,
            220,
            MotionPreset::SlideInRight,
        ),
    };
    SceneAsset {
        filename,
        x,
        y,
        width,
        motion,
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenderTimeline {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub fps: u16,
    pub scenes: Vec<RenderScene>,
    pub narration_path: Option<PathBuf>,
}

impl Default for RenderTimeline {
    fn default() -> Self {
        Self {
            title: String::new(),
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            fps: DEFAULT_FPS,
            scenes: Vec::new(),
            narration_path: None,
        }
    }
}

impl RenderTimeline {
    pub fn duration_ms(&self) -> u32 {
        self.scenes.iter().map(|scene| scene.duration_ms).sum()
    }

    pub fn validate(&self, catalog: &AssetCatalog) -> Result<(), ProductionError> {
        if self.width == 0 || self.height == 0 || self.width * 16 != self.height * 9 {
            return Err(ProductionError::InvalidTimeline(
                "canvas must use a non-zero 9:16 aspect ratio".into(),
            ));
        }
        if self.fps == 0 || self.fps > 60 {
            return Err(ProductionError::InvalidTimeline(
                "frame rate must be between 1 and 60".into(),
            ));
        }
        const PURPOSES: [ScenePurpose; 6] = [
            ScenePurpose::Hook,
            ScenePurpose::Intro,
            ScenePurpose::ExplanationOne,
            ScenePurpose::ExplanationTwo,
            ScenePurpose::ExplanationThree,
            ScenePurpose::Outro,
        ];
        if self.scenes.len() != PURPOSES.len() {
            return Err(ProductionError::InvalidTimeline(
                "reference design requires exactly six scenes".into(),
            ));
        }
        if self.duration_ms() != 20_000 {
            return Err(ProductionError::InvalidTimeline(format!(
                "reference design must be exactly 20 seconds, got {}ms",
                self.duration_ms()
            )));
        }
        for (index, scene) in self.scenes.iter().enumerate() {
            let expected_purpose = PURPOSES[index];
            if scene.purpose != expected_purpose {
                return Err(ProductionError::InvalidTimeline(format!(
                    "scene {} must be {:?}, not {:?}",
                    index + 1,
                    expected_purpose,
                    scene.purpose
                )));
            }
            if scene.duration_ms != scene.purpose.canonical_duration_ms() {
                return Err(ProductionError::InvalidTimeline(format!(
                    "scene {} must last {}ms",
                    index + 1,
                    scene.purpose.canonical_duration_ms()
                )));
            }
            validate_hex(&scene.background_hex)?;
            if scene.caption.trim().is_empty() || scene.caption.chars().count() > 120 {
                return Err(ProductionError::InvalidTimeline(format!(
                    "scene {} caption must contain 1-120 characters",
                    index + 1
                )));
            }
            if scene.on_screen_text.is_empty() || scene.on_screen_text.len() > 2 {
                return Err(ProductionError::InvalidTimeline(format!(
                    "scene {} must contain one or two on-screen text blocks",
                    index + 1
                )));
            }
            for block in &scene.on_screen_text {
                validate_text_block(block, self.width, self.height)?;
            }
            validate_scene_asset(&scene.bear, catalog, self.width, self.height, "bear")?;
            for asset in &scene.stock_assets {
                validate_scene_asset(asset, catalog, self.width, self.height, "stock")?;
            }
        }
        if let Some(path) = &self.narration_path
            && !path.is_file()
        {
            return Err(ProductionError::MissingFile(path.clone()));
        }
        Ok(())
    }
}

pub struct BasicVideoRenderer {
    ffmpeg: PathBuf,
    font: PathBuf,
}

impl Default for BasicVideoRenderer {
    fn default() -> Self {
        Self {
            ffmpeg: PathBuf::from("/opt/homebrew/bin/ffmpeg"),
            font: PathBuf::from("/System/Library/Fonts/Supplemental/Arial Bold.ttf"),
        }
    }
}

impl BasicVideoRenderer {
    pub fn new(ffmpeg: impl Into<PathBuf>, font: impl Into<PathBuf>) -> Self {
        Self {
            ffmpeg: ffmpeg.into(),
            font: font.into(),
        }
    }

    pub fn render(
        &self,
        timeline: &RenderTimeline,
        catalog: &AssetCatalog,
        output: impl AsRef<Path>,
    ) -> Result<RenderReceipt, ProductionError> {
        timeline.validate(catalog)?;
        if !self.ffmpeg.is_file() {
            return Err(ProductionError::MissingFfmpeg(self.ffmpeg.clone()));
        }
        let font = FontArc::try_from_vec(fs::read(&self.font)?)
            .map_err(|_| ProductionError::InvalidTimeline("caption font is invalid".into()))?;
        let output = output.as_ref();
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = TempDir::new()?;
        let mut rendered_scenes = Vec::new();
        for (index, scene) in timeline.scenes.iter().enumerate() {
            let caption_path = temp.path().join(format!("caption-{index}.png"));
            create_text_overlay_png(
                &caption_path,
                timeline.width,
                timeline.height,
                &scene.on_screen_text,
                &font,
            )?;
            let scene_path = temp.path().join(format!("scene-{index:03}.mp4"));
            self.render_scene(scene, timeline, catalog, &caption_path, &scene_path)?;
            rendered_scenes.push(scene_path);
        }
        let concat_path = temp.path().join("scenes.txt");
        let concat = rendered_scenes
            .iter()
            .map(|path| format!("file '{}'\n", escape_concat_path(path)))
            .collect::<String>();
        fs::write(&concat_path, concat)?;

        let video_only = temp.path().join("video.mp4");
        run_ffmpeg(
            &self.ffmpeg,
            &[
                "-y".into(),
                "-f".into(),
                "concat".into(),
                "-safe".into(),
                "0".into(),
                "-i".into(),
                concat_path.into_os_string(),
                "-vf".into(),
                "tpad=stop_mode=clone:stop_duration=1".into(),
                "-t".into(),
                format!("{:.3}", timeline.duration_ms() as f64 / 1000.0).into(),
                "-r".into(),
                timeline.fps.to_string().into(),
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                "veryfast".into(),
                "-crf".into(),
                "20".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-movflags".into(),
                "+faststart".into(),
                video_only.clone().into_os_string(),
            ],
        )?;

        if let Some(narration) = &timeline.narration_path {
            run_ffmpeg(
                &self.ffmpeg,
                &[
                    "-y".into(),
                    "-i".into(),
                    video_only.into_os_string(),
                    "-i".into(),
                    narration.as_os_str().to_owned(),
                    "-map".into(),
                    "0:v:0".into(),
                    "-map".into(),
                    "1:a:0".into(),
                    "-c:v".into(),
                    "copy".into(),
                    "-c:a".into(),
                    "aac".into(),
                    "-shortest".into(),
                    output.as_os_str().to_owned(),
                ],
            )?;
        } else {
            fs::copy(&video_only, output)?;
        }
        let metadata = fs::metadata(output)?;
        Ok(RenderReceipt {
            output_path: output.to_path_buf(),
            duration_ms: timeline.duration_ms(),
            width: timeline.width,
            height: timeline.height,
            scene_count: timeline.scenes.len(),
            bytes: metadata.len(),
            assets: timeline
                .scenes
                .iter()
                .flat_map(|scene| {
                    std::iter::once(scene.bear.filename.clone()).chain(
                        scene
                            .stock_assets
                            .iter()
                            .map(|asset| asset.filename.clone()),
                    )
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            generative_services_used: Vec::new(),
        })
    }

    fn render_scene(
        &self,
        scene: &RenderScene,
        timeline: &RenderTimeline,
        catalog: &AssetCatalog,
        caption_path: &Path,
        output: &Path,
    ) -> Result<(), ProductionError> {
        let duration = scene.duration_ms as f64 / 1000.0;
        let frame_count = (scene.duration_ms as u64 * u64::from(timeline.fps)).div_ceil(1_000);
        let mut inputs = vec![scene.bear.clone()];
        inputs.extend(scene.stock_assets.clone());
        let mut args = vec!["-y".into()];
        for asset in &inputs {
            let record = catalog.approved(&asset.filename)?;
            args.extend([
                "-loop".into(),
                "1".into(),
                "-t".into(),
                format!("{duration:.3}").into(),
                "-i".into(),
                record.local_file_path.clone().into(),
            ]);
        }
        args.extend([
            "-loop".into(),
            "1".into(),
            "-t".into(),
            format!("{duration:.3}").into(),
            "-i".into(),
            caption_path.as_os_str().to_owned(),
        ]);

        let color = scene.background_hex.trim_start_matches('#');
        let mut filter = format!(
            "color=c=0x{color}:s={}x{}:r={}:d={duration:.3}[base]",
            timeline.width, timeline.height, timeline.fps
        );
        let mut previous = "base".to_string();
        for (index, asset) in inputs.iter().enumerate() {
            let scaled = format!("scaled{index}");
            let next = format!("layer{index}");
            filter.push_str(&format!(
                ";[{index}:v]scale={}:-1,format=rgba[{scaled}]",
                asset.width
            ));
            let (x, y) = motion_expression(asset, duration);
            filter.push_str(&format!(
                ";[{previous}][{scaled}]overlay=x='{x}':y='{y}':shortest=1[{next}]"
            ));
            previous = next;
        }
        let caption_input = inputs.len();
        filter.push_str(&format!(
            ";[{caption_input}:v]format=rgba[caption];[{previous}][caption]overlay=0:0:shortest=1,format=yuv420p[out]"
        ));
        args.extend([
            "-filter_complex".into(),
            filter.into(),
            "-map".into(),
            "[out]".into(),
            "-an".into(),
            "-r".into(),
            timeline.fps.to_string().into(),
            "-frames:v".into(),
            frame_count.to_string().into(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "veryfast".into(),
            "-crf".into(),
            "20".into(),
            "-movflags".into(),
            "+faststart".into(),
            output.as_os_str().to_owned(),
        ]);
        run_ffmpeg(&self.ffmpeg, &args)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenderReceipt {
    pub output_path: PathBuf,
    pub duration_ms: u32,
    pub width: u32,
    pub height: u32,
    pub scene_count: usize,
    pub bytes: u64,
    pub assets: Vec<String>,
    pub generative_services_used: Vec<String>,
}

fn validate_scene_asset(
    asset: &SceneAsset,
    catalog: &AssetCatalog,
    canvas_width: u32,
    canvas_height: u32,
    required_tag: &str,
) -> Result<(), ProductionError> {
    let record = catalog.approved(&asset.filename)?;
    if !record
        .tags
        .iter()
        .any(|tag| tag.eq_ignore_ascii_case(required_tag))
    {
        return Err(ProductionError::InvalidTimeline(format!(
            "'{}' must be tagged '{required_tag}'",
            asset.filename
        )));
    }
    if asset.width == 0 || asset.width > canvas_width {
        return Err(ProductionError::InvalidTimeline(format!(
            "'{}' has an invalid render width",
            asset.filename
        )));
    }
    if asset.x < -i32::try_from(asset.width).unwrap_or(i32::MAX)
        || asset.x > i32::try_from(canvas_width).unwrap_or(i32::MAX)
        || asset.y < -i32::try_from(canvas_height).unwrap_or(i32::MAX)
        || asset.y > i32::try_from(canvas_height).unwrap_or(i32::MAX)
    {
        return Err(ProductionError::InvalidTimeline(format!(
            "'{}' is positioned outside the canvas",
            asset.filename
        )));
    }
    Ok(())
}

fn validate_text_block(
    block: &TextBlock,
    canvas_width: u32,
    canvas_height: u32,
) -> Result<(), ProductionError> {
    validate_hex(&block.color_hex)?;
    if block.text.trim().is_empty() || block.text.chars().count() > 100 {
        return Err(ProductionError::InvalidTimeline(
            "on-screen text must contain 1-100 characters".into(),
        ));
    }
    if !(48..=120).contains(&block.font_size) {
        return Err(ProductionError::InvalidTimeline(
            "on-screen text must use a large 48-120px font".into(),
        ));
    }
    if block.width < 240
        || block.x.saturating_add(block.width) > canvas_width
        || block.y >= canvas_height
    {
        return Err(ProductionError::InvalidTimeline(
            "on-screen text block is outside the video frame".into(),
        ));
    }
    Ok(())
}

fn validate_hex(value: &str) -> Result<(), ProductionError> {
    let value = value.trim_start_matches('#');
    if value.len() != 6 || !value.chars().all(|character| character.is_ascii_hexdigit()) {
        return Err(ProductionError::InvalidTimeline(
            "background color must be a six-digit hex value".into(),
        ));
    }
    Ok(())
}

fn motion_expression(asset: &SceneAsset, duration: f64) -> (String, String) {
    let x = asset.x;
    let y = asset.y;
    match asset.motion {
        MotionPreset::Static => (x.to_string(), y.to_string()),
        MotionPreset::GentleBounce => (x.to_string(), format!("{y}+8*sin(2*PI*t/{duration:.3})")),
        MotionPreset::SlideInLeft => (
            format!("if(lt(t,0.35),-w+({x}+w)*t/0.35,{x})"),
            y.to_string(),
        ),
        MotionPreset::SlideInRight => (
            format!("if(lt(t,0.35),W+({x}-W)*t/0.35,{x})"),
            y.to_string(),
        ),
        MotionPreset::SlowScale => (
            format!("{x}+2*sin(2*PI*t/{duration:.3})"),
            format!("{y}+2*sin(2*PI*t/{duration:.3})"),
        ),
    }
}

fn create_text_overlay_png(
    path: &Path,
    width: u32,
    height: u32,
    blocks: &[TextBlock],
    font: &FontArc,
) -> Result<(), ProductionError> {
    let mut image: RgbaImage = ImageBuffer::from_pixel(width, height, Rgba([255, 255, 255, 0]));
    for block in blocks {
        let scale = PxScale::from(f32::from(block.font_size));
        let scaled = font.as_scaled(scale);
        let lines = wrap_text(&block.text, font, scale, block.width as f32);
        let line_height = (scaled.height() + f32::from(block.font_size) * 0.18).ceil() as i32;
        let color = parse_rgba(&block.color_hex)?;
        for (line_index, line) in lines.iter().enumerate() {
            let line_width = text_width(line, font, scale);
            let start_x = block.x as f32 + (block.width as f32 - line_width).max(0.0) / 2.0;
            draw_text_line(
                &mut image,
                font,
                scale,
                start_x,
                block.y as f32 + line_index as f32 * line_height as f32,
                line,
                color,
            );
        }
    }
    image.save(path)?;
    Ok(())
}

fn wrap_text(text: &str, font: &FontArc, scale: PxScale, max_width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if !current.is_empty() && text_width(&candidate, font, scale) > max_width {
            lines.push(current);
            current = word.to_string();
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn text_width(text: &str, font: &FontArc, scale: PxScale) -> f32 {
    let font = font.as_scaled(scale);
    let mut width = 0.0;
    let mut previous = None;
    for character in text.chars() {
        let glyph = font.scaled_glyph(character);
        if let Some(previous) = previous {
            width += font.kern(previous, glyph.id);
        }
        width += font.h_advance(glyph.id);
        previous = Some(glyph.id);
    }
    width
}

fn draw_text_line(
    image: &mut RgbaImage,
    font: &FontArc,
    scale: PxScale,
    x: f32,
    y: f32,
    text: &str,
    color: Rgba<u8>,
) {
    let scaled = font.as_scaled(scale);
    let mut caret = x;
    let baseline = y + scaled.ascent();
    let mut previous = None;
    for character in text.chars() {
        let mut glyph = scaled.scaled_glyph(character);
        if let Some(previous) = previous {
            caret += scaled.kern(previous, glyph.id);
        }
        glyph.position = ab_glyph::point(caret, baseline);
        if let Some(outlined) = font.outline_glyph(glyph.clone()) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                let px = bounds.min.x.floor() as i32 + gx as i32;
                let py = bounds.min.y.floor() as i32 + gy as i32;
                if px >= 0 && py >= 0 && px < image.width() as i32 && py < image.height() as i32 {
                    let alpha = (coverage * 255.0).round() as u8;
                    image.put_pixel(
                        px as u32,
                        py as u32,
                        Rgba([color.0[0], color.0[1], color.0[2], alpha]),
                    );
                }
            });
        }
        caret += scaled.h_advance(glyph.id);
        previous = Some(glyph.id);
    }
}

fn parse_rgba(value: &str) -> Result<Rgba<u8>, ProductionError> {
    validate_hex(value)?;
    let value = value.trim_start_matches('#');
    let red = u8::from_str_radix(&value[0..2], 16).expect("hex was validated");
    let green = u8::from_str_radix(&value[2..4], 16).expect("hex was validated");
    let blue = u8::from_str_radix(&value[4..6], 16).expect("hex was validated");
    Ok(Rgba([red, green, blue, 255]))
}

fn run_ffmpeg(ffmpeg: &Path, args: &[std::ffi::OsString]) -> Result<(), ProductionError> {
    let output = Command::new(ffmpeg).args(args).output()?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("FFmpeg exited without a diagnostic");
    Err(ProductionError::Ffmpeg(detail.into()))
}

fn escape_concat_path(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "'\\''")
}

pub fn summarize_catalog(catalog: &AssetCatalog) -> BTreeMap<String, usize> {
    let mut summary = BTreeMap::new();
    for asset in &catalog.assets {
        for tag in &asset.tags {
            *summary.entry(tag.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(path: &Path, width: u32, height: u32, color: [u8; 4]) {
        ImageBuffer::from_pixel(width, height, Rgba(color))
            .save(path)
            .unwrap();
    }

    fn asset(path: &Path, filename: &str, tags: &[&str], approved: bool) -> AssetRecord {
        let (width, height) = image::image_dimensions(path).unwrap();
        AssetRecord {
            filename: filename.into(),
            source: "owner supplied test asset".into(),
            creator: Some("Connor".into()),
            license: "owner supplied".into(),
            allowed_usage: "Eevee production tests".into(),
            tags: tags.iter().map(|tag| (*tag).into()).collect(),
            approval_status: if approved { "approved" } else { "pending" }.into(),
            local_file_path: path.to_string_lossy().into_owned(),
            width,
            height,
        }
    }

    fn import_request(filename: &str, kind: AssetKind, pose: Option<&str>) -> ImportAssetRequest {
        ImportAssetRequest {
            display_filename: filename.into(),
            kind,
            pose: pose.map(str::to_string),
            source: "owner supplied".into(),
            creator: Some("Connor".into()),
            license: "owner supplied".into(),
            allowed_usage: "Eevee educational videos".into(),
            tags: vec!["education".into()],
        }
    }

    fn reference_scenes(bear_filename: &str, stock_filename: Option<&str>) -> Vec<RenderScene> {
        let purposes = [
            ScenePurpose::Hook,
            ScenePurpose::Intro,
            ScenePurpose::ExplanationOne,
            ScenePurpose::ExplanationTwo,
            ScenePurpose::ExplanationThree,
            ScenePurpose::Outro,
        ];
        let captions = [
            "Have you ever looked up at the night sky?",
            "And wondered why we see stars?",
            "Stars are always there.",
            "But Earth spins around.",
            "The Sun's light is too bright to see them.",
            "When it's dark, we see the stars!",
        ];
        purposes
            .into_iter()
            .enumerate()
            .map(|(index, purpose)| RenderScene {
                purpose,
                duration_ms: purpose.canonical_duration_ms(),
                background_hex: if index == 4 { "#fff0a6" } else { "#d9efff" }.into(),
                caption: captions[index].into(),
                on_screen_text: vec![TextBlock {
                    text: captions[index].into(),
                    x: 500,
                    y: 260,
                    width: 520,
                    font_size: 78,
                    color_hex: "#000000".into(),
                }],
                bear: SceneAsset {
                    filename: bear_filename.into(),
                    x: 40,
                    y: 850,
                    width: 520,
                    motion: if matches!(purpose, ScenePurpose::Hook | ScenePurpose::Outro) {
                        MotionPreset::GentleBounce
                    } else {
                        MotionPreset::Static
                    },
                },
                stock_assets: stock_filename
                    .map(|filename| SceneAsset {
                        filename: filename.into(),
                        x: 650,
                        y: 850,
                        width: 260,
                        motion: MotionPreset::SlideInRight,
                    })
                    .into_iter()
                    .collect(),
            })
            .collect()
    }

    fn reference_plan(scene_count: usize) -> ReferenceDesignPlan {
        ReferenceDesignPlan {
            title: "Why stars shine".into(),
            scenes: (0..scene_count)
                .map(|index| ReferenceScenePlan {
                    voiceover: format!("Voiceover line {}.", index + 1),
                    primary_text: format!("On-screen line {}.", index + 1),
                    secondary_text: (index == 5).then(|| "Pretty cool, right?".into()),
                    bear_pose_asset: format!("bear-pose-{index}.png"),
                    stock_assets: if index == 2 {
                        vec!["stars.png".into()]
                    } else {
                        Vec::new()
                    },
                })
                .collect(),
            narration_path: None,
        }
    }

    #[test]
    fn reference_compiler_locks_design_timing_layout_and_format() {
        let timeline = reference_plan(6).compile().unwrap();
        assert_eq!(
            (timeline.width, timeline.height, timeline.fps),
            (1080, 1920, 30)
        );
        assert_eq!(timeline.duration_ms(), 20_000);
        assert_eq!(
            timeline
                .scenes
                .iter()
                .map(|scene| scene.duration_ms)
                .collect::<Vec<_>>(),
            vec![3_000, 3_000, 4_000, 4_000, 4_000, 2_000]
        );
        assert!(
            timeline.scenes[..4]
                .iter()
                .all(|scene| scene.background_hex == "#d9efff")
        );
        assert_eq!(timeline.scenes[4].background_hex, "#fff0a6");
        assert_eq!(timeline.scenes[5].on_screen_text.len(), 2);
        assert_eq!(timeline.scenes[5].on_screen_text[1].color_hex, "#35439b");
        assert!(timeline.scenes.iter().all(|scene| {
            scene.on_screen_text[0].color_hex == "#000000"
                && scene.on_screen_text[0].font_size == 76
        }));
    }

    #[test]
    fn reference_compiler_rejects_any_scene_count_other_than_six() {
        assert!(matches!(
            reference_plan(5).compile(),
            Err(ProductionError::InvalidTimeline(_))
        ));
        assert!(matches!(
            reference_plan(7).compile(),
            Err(ProductionError::InvalidTimeline(_))
        ));
    }

    #[test]
    fn managed_library_requires_explicit_approval_and_survives_restart() {
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("source.png");
        png(&source, 120, 180, [170, 110, 70, 0]);
        let library_root = temp.path().join("library");
        let mut library = ManagedAssetLibrary::open(&library_root).unwrap();
        let imported = library
            .import_png(
                &source,
                import_request("bear-normal.png", AssetKind::BearPose, Some("normal")),
            )
            .unwrap()
            .clone();
        assert_eq!(imported.record.approval_status, "pending");
        assert!(library.approved_catalog().unwrap().assets.is_empty());

        library
            .set_approval(&imported.id, ApprovalStatus::Approved)
            .unwrap();
        drop(library);

        let reopened = ManagedAssetLibrary::open(&library_root).unwrap();
        let approved = reopened.approved_catalog().unwrap();
        assert_eq!(approved.assets.len(), 1);
        assert_eq!(approved.assets[0].filename, "bear-normal.png");
        assert!(approved.assets[0].tags.contains(&"normal".into()));
    }

    #[test]
    fn managed_library_rejects_duplicate_content_and_opaque_bear_poses() {
        let temp = TempDir::new().unwrap();
        let opaque = temp.path().join("opaque.png");
        let transparent = temp.path().join("transparent.png");
        png(&opaque, 120, 180, [170, 110, 70, 255]);
        png(&transparent, 120, 180, [170, 110, 70, 0]);
        let mut library = ManagedAssetLibrary::open(temp.path().join("library")).unwrap();

        assert!(matches!(
            library.import_png(
                &opaque,
                import_request("bear-opaque.png", AssetKind::BearPose, Some("normal"))
            ),
            Err(ProductionError::BearPoseNotTransparent(_))
        ));

        library
            .import_png(
                &transparent,
                import_request("bear.png", AssetKind::BearPose, Some("normal")),
            )
            .unwrap();
        assert!(matches!(
            library.import_png(
                &transparent,
                import_request("bear-copy.png", AssetKind::BearPose, Some("normal"))
            ),
            Err(ProductionError::DuplicateAsset(_))
        ));
    }

    #[test]
    fn background_removal_preserves_enclosed_white_details() {
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("bear-on-white.png");
        let output = temp.path().join("bear-transparent.png");
        let mut image = RgbaImage::from_pixel(9, 9, Rgba([255, 255, 255, 255]));
        for y in 2..=6 {
            for x in 2..=6 {
                image.put_pixel(x, y, Rgba([150, 90, 55, 255]));
            }
        }
        image.put_pixel(4, 4, Rgba([255, 255, 255, 255]));
        image.save(&source).unwrap();

        let receipt = remove_edge_connected_white_background(
            &source,
            &output,
            WhiteBackgroundOptions::default(),
        )
        .unwrap();
        let prepared = image::open(&output).unwrap().to_rgba8();
        assert_eq!(receipt.pixels_made_transparent, 56);
        assert_eq!(prepared.get_pixel(0, 0).0[3], 0);
        assert_eq!(prepared.get_pixel(4, 4).0, [255, 255, 255, 255]);
        assert!(receipt.generative_services_used.is_empty());
    }

    #[test]
    fn prepared_bear_can_be_approved_and_rendered_end_to_end() {
        let renderer = BasicVideoRenderer::default();
        if !renderer.ffmpeg.is_file() {
            return;
        }
        let temp = TempDir::new().unwrap();
        let source = temp.path().join("bear-on-white.png");
        let prepared = temp.path().join("bear-prepared.png");
        let mut image = RgbaImage::from_pixel(240, 320, Rgba([255, 255, 255, 255]));
        for y in 40..280 {
            for x in 40..200 {
                image.put_pixel(x, y, Rgba([170, 110, 70, 255]));
            }
        }
        image.save(&source).unwrap();
        remove_edge_connected_white_background(
            &source,
            &prepared,
            WhiteBackgroundOptions::default(),
        )
        .unwrap();

        let mut library = ManagedAssetLibrary::open(temp.path().join("library")).unwrap();
        let imported = library
            .import_png(
                &prepared,
                import_request("bear-normal.png", AssetKind::BearPose, Some("normal")),
            )
            .unwrap()
            .clone();
        library
            .set_approval(&imported.id, ApprovalStatus::Approved)
            .unwrap();
        let catalog = library.approved_catalog().unwrap();
        let timeline = RenderTimeline {
            title: "Prepared bear smoke test".into(),
            scenes: reference_scenes("bear-normal.png", None),
            ..RenderTimeline::default()
        };
        let output = temp.path().join("prepared-bear.mp4");
        let receipt = renderer.render(&timeline, &catalog, &output).unwrap();
        assert!(output.is_file());
        assert!(receipt.bytes > 10_000);
        assert!(receipt.generative_services_used.is_empty());
    }

    #[test]
    fn catalog_requires_approved_licensed_existing_assets() {
        let temp = TempDir::new().unwrap();
        let bear = temp.path().join("bear.png");
        png(&bear, 200, 300, [170, 110, 70, 255]);
        let catalog = AssetCatalog {
            assets: vec![asset(&bear, "bear.png", &["bear", "normal"], false)],
        };
        catalog.validate().unwrap();
        assert!(matches!(
            catalog.approved("bear.png"),
            Err(ProductionError::UnapprovedAsset(_))
        ));
        assert!(catalog.search_approved(&["bear"]).is_empty());
    }

    #[test]
    fn timeline_rejects_missing_assets_and_non_vertical_canvas() {
        let temp = TempDir::new().unwrap();
        let bear = temp.path().join("bear.png");
        png(&bear, 200, 300, [170, 110, 70, 255]);
        let catalog = AssetCatalog {
            assets: vec![asset(&bear, "bear.png", &["bear", "normal"], true)],
        };
        let scene = RenderScene {
            purpose: ScenePurpose::Hook,
            duration_ms: 20_000,
            background_hex: "#ffffff".into(),
            caption: "Why do stars shine?".into(),
            on_screen_text: vec![TextBlock {
                text: "Why do stars shine?".into(),
                x: 500,
                y: 300,
                width: 500,
                font_size: 72,
                color_hex: "#000000".into(),
            }],
            bear: SceneAsset {
                filename: "missing.png".into(),
                x: 80,
                y: 900,
                width: 400,
                motion: MotionPreset::Static,
            },
            stock_assets: vec![],
        };
        let timeline = RenderTimeline {
            title: "Stars".into(),
            width: 1920,
            height: 1080,
            fps: 30,
            scenes: vec![scene],
            narration_path: None,
        };
        assert!(matches!(
            timeline.validate(&catalog),
            Err(ProductionError::InvalidTimeline(_))
        ));
    }

    #[test]
    fn renders_a_real_non_generative_vertical_video_when_ffmpeg_is_available() {
        let renderer = BasicVideoRenderer::default();
        if !renderer.ffmpeg.is_file() {
            return;
        }
        let temp = TempDir::new().unwrap();
        let bear = temp.path().join("bear.png");
        let star = temp.path().join("star.png");
        png(&bear, 240, 320, [170, 110, 70, 255]);
        png(&star, 160, 160, [255, 210, 0, 255]);
        let catalog = AssetCatalog {
            assets: vec![
                asset(&bear, "bear.png", &["bear", "normal"], true),
                asset(&star, "star.png", &["stock", "space", "star"], true),
            ],
        };
        let timeline = RenderTimeline {
            title: "Why stars shine".into(),
            scenes: reference_scenes("bear.png", Some("star.png")),
            ..RenderTimeline::default()
        };
        let output = temp.path().join("short.mp4");
        let receipt = renderer.render(&timeline, &catalog, &output).unwrap();
        assert!(output.is_file());
        assert!(receipt.bytes > 10_000);
        assert_eq!(receipt.duration_ms, 20_000);
        assert_eq!(receipt.scene_count, 6);
        assert!(receipt.generative_services_used.is_empty());
    }
}
