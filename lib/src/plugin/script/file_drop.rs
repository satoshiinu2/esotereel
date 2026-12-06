//! ファイルドロップハンドラ（`handle_file_drop`）へ渡すコンテキストです。
//!
//! 従来はパス文字列だけを渡していましたが、素材の寸法・長さや配置設定を
//! ハンドラが判断材料にできるよう、コンテキストオブジェクトにしました。
//! クリップの長さはプロパティではないため、戻り値のプロパティマップとは
//! 別に `set_clip_duration` で指定します。

use std::sync::{Arc, Mutex};

use rhai::Dynamic;

use crate::{decode::probe::MediaInfo, settings::AppSettings, util::result::MutexExt};

/// `handle_file_drop(ctx)` の引数です。
///
/// スクリプトからは次のプロパティ／メソッドでアクセスします。
/// 取れなかったメディア情報は `()` になります。
///
/// - `ctx.path`: ドロップされたファイルのパス（文字列）
/// - `ctx.width` / `ctx.height`: 素材の寸法（ピクセル、整数）
/// - `ctx.duration`: 素材の長さ（秒、浮動小数点数）
/// - `ctx.fit_to_screen`: 配置設定（`clip.drop_fit_to_screen`）
/// - `ctx.canvas_width` / `ctx.canvas_height`: 画面いっぱいの基準寸法
/// - `ctx.set_clip_duration(seconds)`: クリップの長さを秒で指定する
/// - `ctx.clip_duration`: 指定済みのクリップ長（秒）
#[derive(Clone)]
pub struct FileDropContext {
    path: String,
    media: Option<MediaInfo>,
    fit_to_screen: bool,
    canvas_width: u64,
    canvas_height: u64,
    clip_duration_seconds: Arc<Mutex<Option<f64>>>,
}

impl FileDropContext {
    pub fn new(path: String, media: Option<MediaInfo>, settings: &AppSettings) -> Self {
        Self {
            path,
            media,
            fit_to_screen: settings.clip_drop_fit_to_screen,
            canvas_width: settings.clip_canvas_width,
            canvas_height: settings.clip_canvas_height,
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

fn optional_int(value: Option<u32>) -> Dynamic {
    match value {
        Some(value) => Dynamic::from(value as i64),
        None => Dynamic::UNIT,
    }
}

fn optional_float(value: Option<f64>) -> Dynamic {
    match value {
        Some(value) => Dynamic::from(value),
        None => Dynamic::UNIT,
    }
}

/// ファイルドロップ用 API をエンジンへ登録する。
///
/// コンテキストはハンドラ自身の入力なので権限ではゲートしない。
/// メディア情報の取得（プローブ）側は `media` 権限でゲートし、
/// 権限が無ければ寸法・長さは `()` になる。
pub(crate) fn register_file_drop_api(engine: &mut rhai::Engine) {
    engine.register_type_with_name::<FileDropContext>("FileDropContext");
    engine.register_get("path", |ctx: &mut FileDropContext| ctx.path.clone());
    engine.register_get("width", |ctx: &mut FileDropContext| {
        optional_int(ctx.media.and_then(|media| media.width))
    });
    engine.register_get("height", |ctx: &mut FileDropContext| {
        optional_int(ctx.media.and_then(|media| media.height))
    });
    engine.register_get("duration", |ctx: &mut FileDropContext| {
        optional_float(ctx.media.and_then(|media| media.duration_seconds))
    });
    engine.register_get("fit_to_screen", |ctx: &mut FileDropContext| ctx.fit_to_screen);
    engine.register_get("canvas_width", |ctx: &mut FileDropContext| {
        ctx.canvas_width as i64
    });
    engine.register_get("canvas_height", |ctx: &mut FileDropContext| {
        ctx.canvas_height as i64
    });
    engine.register_get("clip_duration", |ctx: &mut FileDropContext| {
        optional_float(ctx.clip_duration_seconds())
    });
    engine.register_fn(
        "set_clip_duration",
        |ctx: &mut FileDropContext, seconds: f64| ctx.set_clip_duration(seconds),
    );
}
