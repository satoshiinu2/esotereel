// Corner Deform 変換スクリプト
// [[requires]] 先の props を get_offsets へ渡し、四隅オフセット
// （[x, y] ×4）を Params メンバー名に合わせてスカラー展開
// 結果はグローバル変数 `params` の値
import "../components/corner_deform" as cd;

fn build_inputs(props) {
    let corners = cd::get_offsets(props.corner_deform);
    let tl = corners[0];
    let tr = corners[1];
    let br = corners[2];
    let bl = corners[3];
    #{
        params: #{
            top_left_x: tl[0],
            top_left_y: tl[1],
            top_right_x: tr[0],
            top_right_y: tr[1],
            bottom_right_x: br[0],
            bottom_right_y: br[1],
            bottom_left_x: bl[0],
            bottom_left_y: bl[1],
        },
    }
}
