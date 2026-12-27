//! ファイルドロップ引数。寸法・長さ・配置設定を判断材料として渡す。
//! クリップ長はプロパティでないため `set_clip_duration` で別指定

use std::sync::{Arc, Mutex};

use rhai::Dynamic;

use crate::{
    decode::probe::MediaInfo,
    project::{Resolution, ids::AssetRef},
    util::result::MutexExt,
};

/// `handle_file_drop(ctx)` の引数。取れないメディア情報は `()`
///
/// - `ctx.path`: パス（文字列） / `ctx.asset_ref`: `AssetRef`
/// - `ctx.dropped`: 素材寸法（`Size`） / `ctx.canvas`: タイムライン解像度
/// - `ctx.duration`: 素材の長さ（秒） / `ctx.fit_to_screen`: 配置設定
/// - `ctx.set_clip_duration(seconds)` / `ctx.clip_duration`: クリップ長（秒）
#[derive(Clone)]
pub struct FileDropContext {
    path: String,
    asset_ref: AssetRef,
    media: Option<MediaInfo>,
    fit_to_screen: bool,
    canvas: Resolution,
    clip_duration_seconds: Arc<Mutex<Option<f64>>>,
}

impl FileDropContext {
    pub fn new(
        path: String,
        asset_ref: AssetRef,
        media: Option<MediaInfo>,
        fit_to_screen: bool,
        canvas: Resolution,
    ) -> Self {
        Self {
            path,
            asset_ref,
            media,
            fit_to_screen,
            canvas,
            clip_duration_seconds: Arc::new(Mutex::new(None)),
        }
    }

    /// ハンドラが指定したクリップ長（秒）。未指定なら `None` です。
    pub fn clip_duration_seconds(&self) -> Option<f64> {
        self.clip_duration_seconds
            .lock_or_err()
            .ok()
            .and_then(|guard| *guard)
    }

    fn set_clip_duration(&mut self, seconds: f64) -> Result<(), Box<rhai::EvalAltResult>> {
        if !seconds.is_finite() || seconds <= 0.0 {
            return Err(format!(
                "clip duration must be a positive finite number of seconds, got {seconds}"
            )
            .into());
        }
        let mut guard = self
            .clip_duration_seconds
            .lock_or_err()
            .map_err(|error| -> Box<rhai::EvalAltResult> { error.to_string().into() })?;
        *guard = Some(seconds);
        Ok(())
    }
}

fn optional_float(value: Option<f64>) -> Dynamic {
    match value {
        Some(value) => Dynamic::from(value),
        None => Dynamic::UNIT,
    }
}

/// `Size` を Rhai へ公開。`width` / `height` は名前付きアクセスのみ
/// （インデックスアクセスなし）
fn register_size_type(engine: &mut rhai::Engine) {
    engine.register_type_with_name::<Resolution>("Size");
    engine.register_get("width", |size: &mut Resolution| size.width as i64);
    engine.register_get("height", |size: &mut Resolution| size.height as i64);
}

/// ファイルドロップ API 登録。コンテキスト自体は権限ゲートなし。
/// プローブ側は `media` 権限ゲート（なしなら寸法・長さは `()`）
pub(crate) fn register_file_drop_api(engine: &mut rhai::Engine) {
    register_size_type(engine);
    engine.register_type_with_name::<FileDropContext>("FileDropContext");
    engine.register_get("path", |ctx: &mut FileDropContext| ctx.path.clone());
    engine.register_get("asset_ref", |ctx: &mut FileDropContext| ctx.asset_ref);
    engine.register_get("dropped", |ctx: &mut FileDropContext| {
        match (
            ctx.media.and_then(|media| media.width),
            ctx.media.and_then(|media| media.height),
        ) {
            (Some(width), Some(height)) => Dynamic::from(Resolution::new(width, height)),
            _ => Dynamic::UNIT,
        }
    });
    engine.register_get("canvas", |ctx: &mut FileDropContext| {
        Dynamic::from(ctx.canvas)
    });
    engine.register_get("duration", |ctx: &mut FileDropContext| {
        optional_float(ctx.media.and_then(|media| media.duration_seconds))
    });
    engine.register_get("fit_to_screen", |ctx: &mut FileDropContext| {
        ctx.fit_to_screen
    });
    engine.register_get("clip_duration", |ctx: &mut FileDropContext| {
        optional_float(ctx.clip_duration_seconds())
    });
    engine.register_fn(
        "set_clip_duration",
        |ctx: &mut FileDropContext, seconds: f64| ctx.set_clip_duration(seconds),
    );
}
