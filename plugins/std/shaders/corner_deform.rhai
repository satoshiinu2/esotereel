// Corner Deform の変換スクリプト。
//
// [[requires]] で解決した四隅オフセット（[x, y] の配列）を、WGSL の
// Params 構造体のメンバー名に合わせてスカラーへ展開し、
// グローバル変数名 `params` の値として返す。
fn build_inputs(props) {
    let tl = props.top_left;
    let tr = props.top_right;
    let br = props.bottom_right;
    let bl = props.bottom_left;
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
