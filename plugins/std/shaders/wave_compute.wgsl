// Wave (Compute): 正弦波変形を compute パスで storage buffer 上の
// 頂点へ適用（頂点シェーダではない）
//
// - シェーダ1つ = compute パス1回、入力は常に元のバッファ
// - lib が in / out を入れ替えて ping-pong、最後の出力を描画
//   入力へ出力バッファを渡すと毎フレーム累積するため禁止
// - 描画側は変形なし頂点シェーダ（shape.wgsl 相当）
//   変形ありと組み合わせると二重がけ
// - 隣の頂点も読める（vertices_in[base - 9u] 等）
//   平滑化・揺れ伝播のような変形が可能
//
// レイアウト注意: lib の Vertex は #[repr(C)] 36 バイト
// （lib/src/render/vertex.rs）。WGSL の vec3<f32> は 16 バイト
// アラインで struct 化すると 48 バイトになり不一致
// ここは array<f32> を CLIP_VERTEX_FLOATS 個ずつで扱う
// 頂点定義は core::common（lib 提供）から import

import core::common::CLIP_VERTEX_FLOATS;

struct Params {
    time: f32,
    amplitude: f32,
    frequency: f32,
    speed: f32,
}

@group(0) @binding(0)
var<uniform> params: Params;

// @group(1): ping-pong する頂点バッファ。in は read 専用、out は read_write。
@group(1) @binding(0)
var<storage, read> vertices_in: array<f32>;
@group(1) @binding(1)
var<storage, read_write> vertices_out: array<f32>;

@compute @workgroup_size(64)
fn deform_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    // dispatch 数は lib が ceil(頂点数 / 64) で決める。余りはここで弾く。
    if (i >= arrayLength(&vertices_in) / CLIP_VERTEX_FLOATS) {
        return;
    }

    let base = i * CLIP_VERTEX_FLOATS;

    // 頂点全体をコピーしてから、position.y だけ書き換える。
    for (var k: u32 = 0u; k < CLIP_VERTEX_FLOATS; k++) {
        vertices_out[base + k] = vertices_in[base + k];
    }

    let x = vertices_in[base];
    let y = vertices_in[base + 1u];
    vertices_out[base + 1u] = y + sin(x * params.frequency + params.time * params.speed) * params.amplitude;
}
