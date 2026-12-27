extern crate ffmpeg_next as ffmpeg;

use ffmpeg::codec::Id as CodecId;
use ffmpeg::codec::decoder::Video as VideoDecoder;
use ffmpeg::format::{Pixel, context::{Input, StreamIo}, input};
use ffmpeg::media::Type;
use ffmpeg::software::scaling::{context::Context as Scaler, flag::Flags};
use ffmpeg::util::frame::video::Video;
use std::fs::File;
use std::mem;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use crate::decode::growing::{GrowingFile, UploadProgress};
use crate::project::MediaSec;
use crate::project::ids::ResourceId;
use crate::responses::Response;
use crate::util::result::{EsotereelError, EsotereelResult};
use anyhow::Context;

/// FFmpeg の時間基準（マイクロ秒単位）です。
const AV_TIME_BASE: f64 = 1_000_000.0;

/// フレーム単位デコード。`Input` / `VideoDecoder` / スケーラ保持。
/// Client 側の独立経路（サーバーストリームとは別）
pub struct VideoStreamer {
    pub ictx: Input,
    decoder: VideoDecoder,
    scaler: Scaler,
    pub video_stream_index: usize,
    pub time_base: f64,
    pub last_pts: Option<i64>,
    needs_discontinuity_flag: bool,
    generation: u64,
}

impl VideoStreamer {
    /// 動画ファイルを開き、デコーダとスケーラを初期化します。
    ///
    /// 出力サイズを指定できるため、プレビュー時に低解像度でデコードして高速化できます。
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self, ffmpeg::Error> {
        Self::from_input(input(&path)?)
    }

    /// アップロード中ファイルを開く。[`GrowingFile`] 経由で未到着は待機、
    /// 完了前にデコード開始可。制約は `decode::growing` 参照
    pub fn new_growing<P: AsRef<Path>>(
        path: P,
        progress: Arc<UploadProgress>,
    ) -> Result<Self, ffmpeg::Error> {
        let path = path.as_ref();
        let file = File::open(path).map_err(|error| match error.raw_os_error() {
            Some(errno) => ffmpeg::Error::from(-errno),
            None => ffmpeg::Error::Unknown,
        })?;
        let growing = GrowingFile::new(file, progress);
        let io = StreamIo::from_read_seek(growing)?;
        let hint = path.file_name().and_then(|name| name.to_str());
        let ictx = ffmpeg::format::input_from_stream(io, hint, None)?;
        Self::from_input(ictx)
    }

    /// 開かれた入力からデコーダとスケーラを初期化します。
    fn from_input(ictx: Input) -> Result<Self, ffmpeg::Error> {
        let stream = ictx
            .streams()
            .best(Type::Video)
            .ok_or(ffmpeg::Error::StreamNotFound)?;

        let video_stream_index = stream.index();
        let time_base = f64::from(stream.time_base());

        let context_decoder =
            ffmpeg::codec::context::Context::from_parameters(stream.parameters())?;
        let decoder = context_decoder.decoder().video()?;

        // 出力サイズを指定できるようにすると、プレビュー時に低解像度でデコードできて高速
        let scaler = Scaler::get(
            decoder.format(),
            decoder.width(),
            decoder.height(),
            Pixel::RGBA,
            decoder.width(),
            decoder.height(),
            Flags::BILINEAR,
        )?;

        Ok(Self {
            ictx,
            decoder,
            scaler,
            video_stream_index,
            time_base,
            last_pts: None,
            needs_discontinuity_flag: false,
            generation: 0,
        })
    }

    /// 世代番号を 1 増やして返します。
    pub fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    /// 次フレームをデコードして RGBA で返す。失敗パケットはスキップ
    pub fn next_frame(&mut self) -> Option<Video> {
        let mut decoded = Video::empty();

        // パケットを読み込み、デコーダに流し込む
        for (stream, packet) in self.ictx.packets() {
            if stream.index() != self.video_stream_index {
                continue;
            }

            // デコーダへの送信または受信が失敗した場合は次のパケットへ
            if self.decoder.send_packet(&packet).is_err() {
                continue;
            }
            if self.decoder.receive_frame(&mut decoded).is_err() {
                continue;
            }

            // スケーリング処理
            let mut rgb_frame =
                Video::new(Pixel::RGBA, self.decoder.width(), self.decoder.height());
            self.scaler.run(&decoded, &mut rgb_frame).ok()?;
            rgb_frame.set_pts(decoded.pts()); // PTSをコピーして保持
            self.last_pts = decoded.pts();
            return Some(rgb_frame);
        }
        None
    }

    /// 指定秒数のフレーム取得。直前キーフレームへシークし、
    /// 目的秒数を超えるまでデコード
    pub fn get_frame_at_time(&mut self, seconds: MediaSec) -> Option<Video> {
        // 1. 指定位置の直前のキーフレームへシーク
        if self.seek(seconds).is_err() {
            return None;
        }

        // 2. 目的の秒数を超えるまでデコードを進める
        while let Some(frame) = self.next_frame() {
            let current_pts = frame.pts().unwrap_or(0) as f64 * self.time_base;
            if current_pts >= seconds {
                return Some(frame);
            }
        }
        None
    }

    /// 初期化パケット構築（コーデック ID・解像度・時間基準・extradata）。
    /// コーデック ID は `transmute` で `u16` 化
    pub fn get_init_packet(&self, path: &str, resource_id: ResourceId) -> Response {
        let codec_id = self.codec_id();
        let width = self.width();
        let height = self.height();
        let extradata = self.extradata().unwrap_or(&[]).to_vec();
        let time_base = self.time_base;

        let codec_id = unsafe { std::mem::transmute(codec_id) };

        Response::StreamMetadata {
            path: path.to_owned(),
            resource_id,
            codec_id,
            width,
            height,
            time_base,
            extradata,
        }
    }
    /// 範囲データをバッチ取得。開始時刻でソートし範囲ごとに処理、
    /// 最後に `StreamDataEnd` 追加
    pub fn fetch_stream_data_batch(
        &mut self,
        resource_id: ResourceId,
        mut ranges: Vec<Range<MediaSec>>,
        generation: u64,
    ) -> EsotereelResult<Vec<Response>> {
        // 範囲はネットワーク経由で届く。個数と値域を検証しないと、1リクエストで
        // ファイル全体の読み直しを何度も強制できてしまう。
        const MAX_RANGES: usize = 256;
        if ranges.len() > MAX_RANGES {
            return Err(EsotereelError::DecodeError(format!(
                "too many fetch ranges: {} (max {MAX_RANGES})",
                ranges.len()
            ))
            .into());
        }
        for range in &ranges {
            if !range.start.is_finite() || !range.end.is_finite() || range.end < range.start {
                return Err(EsotereelError::DecodeError(format!(
                    "invalid fetch range: {range:?}"
                ))
                .into());
            }
        }

        ranges.sort_by(|a, b| a.start.total_cmp(&b.start));

        let mut to_sends = Vec::new();
        for range in &ranges {
            to_sends.extend(self.fetch_stream_data_single(
                resource_id,
                range.clone(),
                generation,
            )?);
        }

        to_sends.push(Response::StreamDataEnd {
            resource_id,
            fetched_ranges: ranges,
            generation,
        });

        Ok(to_sends)
    }

    /// 単一範囲のデータ取得。遠ければシーク、パケットを順に読み出し、
    /// 範囲終了時刻で終了
    fn fetch_stream_data_single(
        &mut self,
        resource_id: ResourceId,
        seek_sec_range: Range<MediaSec>,
        generation: u64,
    ) -> EsotereelResult<Vec<Response>> {
        let current_time = self.last_pts.map(|pts| pts as f64 * self.time_base);
        let needs_seek = match current_time {
            Some(t) => {
                // 現在位置が要求開始位置より後にある場合、または
                // 前方に離れすぎている場合はシークを実行する
                t > seek_sec_range.start || t < seek_sec_range.start - 1.0
            }
            None => true,
        };

        if needs_seek {
            self.seek(seek_sec_range.start)
                .context("Failed to seek during range request")?;
            self.needs_discontinuity_flag = true;
        }

        let mut to_sends = Vec::new();

        // packets()ではなくread_packet()を直接ループ
        let mut packet = ffmpeg::Packet::empty();
        while packet.read(&mut self.ictx).is_ok() {
            if packet.stream() != self.video_stream_index {
                continue;
            }

            let pts = packet.pts();
            let dts = packet.dts();
            let packet_time = pts.map(|p| p as f64 * self.time_base).unwrap_or(0.0);

            self.last_pts = pts;

            let res = Response::StreamData {
                resource_id,
                data: packet.data().map(|d| d.to_vec()).unwrap_or_default(),
                pts,
                dts,
                is_key: packet.is_key(),
                discontinuous: mem::take(&mut self.needs_discontinuity_flag),
                generation,
            };
            to_sends.push(res);

            if packet_time >= seek_sec_range.end {
                break;
            }
        }

        Ok(to_sends)
    }

    /// 指定秒数（タイムスタンプ）にシークします。
    ///
    /// デコーダをフラッシュし、`last_pts` をリセットします。
    pub fn seek(&mut self, seconds: MediaSec) -> Result<(), ffmpeg::Error> {
        let timestamp = (seconds * AV_TIME_BASE) as i64;
        self.ictx.seek(timestamp, ..timestamp)?;
        self.decoder.flush();
        self.last_pts = None;
        Ok(())
    }

    /// コーデック ID を返します。
    pub fn codec_id(&self) -> CodecId {
        self.decoder.id()
    }

    /// 動画の幅を返します。
    pub fn width(&self) -> u32 {
        self.decoder.width()
    }

    /// 動画の高さを返します。
    pub fn height(&self) -> u32 {
        self.decoder.height()
    }

    /// extradata を `Option` で返す。`AVCodecContext` からポインタ取得、
    /// ヌルチェックの上でスライス化
    pub fn extradata(&self) -> Option<&[u8]> {
        unsafe {
            let codec_context = self.decoder.as_ptr();
            let data = (*codec_context).extradata;
            if data.is_null() {
                None
            } else {
                let size = (*codec_context).extradata_size;
                Some(std::slice::from_raw_parts(data, size as usize))
            }
        }
    }
}
