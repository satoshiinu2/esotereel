// 素材時刻への写像はこのコンポーネントの仕事。クリップ内時刻に
// source_offset（tick）を加えて秒へ変換する。
fn source_time(ctx, props) {
    ctx.clip_time() + props[":#media"].source_offset.to_float() / ctx.tps()
}

fn prefetch(ctx, props) {
    ctx.get_texture(props[":#media"].source, source_time(ctx, props));
}

fn render_frame(ctx, props) {
    // std:media / std:image 共用（関数名衝突回避のため1箇所）
    // std:image は source_offset なしの静止画、素材時刻 0 のフレーム
    let media = props[":#media"];
    let tex = if "source_offset" in media {
        ctx.get_texture(media.source, source_time(ctx, props))
    } else {
        ctx.get_texture(media.source, 0.0)
    };
    let transform = props["transform"];
    ctx.render_video(tex, transform.as_mat4());
}

fn handle_file_drop(ctx) {
    // 自コンポーネントの media プロパティを相対形で参照
    // std:media / std:image 共用（能力関数は1箇所に集約）
    // 静止画は ctx.duration なしのためクリップ長は既定長
    let properties = #{
        ":#media": #{
            source: ctx.asset_ref,
        },
    };

    // 素材寸法が取れたら表示サイズ設定
    // fit_to_screen 時は縦横比維持でキャンバス内、それ以外は実ピクセル
    if ctx.dropped != () {
        let width = ctx.dropped.width.to_float();
        let height = ctx.dropped.height.to_float();
        if ctx.fit_to_screen {
            let scale_x = ctx.canvas.width.to_float() / width;
            let scale_y = ctx.canvas.height.to_float() / height;
            let scale = if scale_x < scale_y { scale_x } else { scale_y };
            width *= scale;
            height *= scale;
        }
        properties["std:transform#transform"] = #{
            scale: [width, height, 1.0],
        };
    }

    // 素材の長さが取れたらクリップ長に合わせる。
    if ctx.duration != () {
        ctx.set_clip_duration(ctx.duration);
    }

    properties
}

fn on_clip_move_observable(props, delta_ticks) {
    // 左エッジ変更（トリム・分割）へ source_offset 追従
    // 全体移動では呼ばれない。props の値に delta_ticks 加算して返す
    let current_offset = props[":#media"].source_offset;
    let new_offset = current_offset + delta_ticks;
    #{
        ":#media/source_offset": new_offset,
    }
}
