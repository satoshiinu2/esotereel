// Corner Deform の変換スクリプト。
//
// [[requires]] 先の corner_deform コンポーネントの関数 get_offsets を
// imports 経由で呼び、四隅オフセット（[x, y] の配列 ×4）を WGSL の
// Params 構造体のメンバー名に合わせてスカラーへ展開し、
// グローバル変数名 `params` の値として返す。
fn build_inputs(props, imports) {
    let corners = imports.get_offsets();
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
