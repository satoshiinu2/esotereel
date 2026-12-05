// Corner Deform コンポーネントの関数群。
//
// シェーダの変換スクリプトから import される純粋関数。引数はこの
// コンポーネントのプロパティ Map（キー = プロパティのローカル名、
// グループ型は入れ子の Map）で、ctx は渡らない。

// 四隅オフセットを [top_left, top_right, bottom_right, bottom_left] の
// 順で返す。各要素は [x, y] の配列。
fn get_offsets(props) {
    let g = props.corner_deform;
    [g.top_left, g.top_right, g.bottom_right, g.bottom_left]
}
