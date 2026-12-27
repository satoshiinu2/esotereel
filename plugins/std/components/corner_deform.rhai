// Corner Deform コンポーネントの関数群
// 変換スクリプトから import される純粋関数
// 引数はプロパティ Map（キー = ローカル名、グループは入れ子 Map）、ctx なし

// 四隅オフセットを [top_left, top_right, bottom_right, bottom_left] の
// 順で返す。各要素は [x, y] の配列。
fn get_offsets(props) {
    let g = props.corner_deform;
    [g.top_left, g.top_right, g.bottom_right, g.bottom_left]
}
