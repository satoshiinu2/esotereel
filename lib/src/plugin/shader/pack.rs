//! 変換スクリプトが返した Map を、WGSL のグローバル変数ごとのバイト列へ詰めるパッカーです。
//!
//! 型情報はすべて WGSL から取ります（naga でパースし、`Layouter` で
//! サイズ／オフセット／ストライドを得る）。Rust 側に対応する構造体は
//! 定義しません。対象は `@group` / `@binding` を持ち、`uniform` または
//! `storage` アドレス空間にあるグローバル変数で、頂点バッファの
//! `vertices_in` / `vertices_out` はランナーが管理するため予約名として
//! 除外します。
//!
//! 値の型が合わない・必須の値が無いなどの失敗はすべて `Err` で返します
//! （データ経路で panic しない）。

use anyhow::{bail, Context};
use naga::{AddressSpace, ArraySize, Handle, Module, ScalarKind, Type, TypeInner};
use rhai::{Dynamic, Map};

use crate::plugin::shader::{align_up, ShaderDefinition};

/// ランナーが ping-pong で管理する予約グローバル名です。
pub const RESERVED_VERTEX_GLOBALS: [&str; 2] = ["vertices_in", "vertices_out"];

/// パック済みバインディングのバッファ種別です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackedBindingKind {
    Uniform,
    Storage { read_only: bool },
}

/// 1 つのグローバル変数分のパック結果です。
#[derive(Debug, Clone, PartialEq)]
pub struct PackedBinding {
    pub group: u32,
    pub binding: u32,
    pub kind: PackedBindingKind,
    pub bytes: Vec<u8>,
}

/// バインドレイアウト構築用に列挙したグローバル変数 1 件です。
#[derive(Debug, Clone, PartialEq)]
pub struct BoundGlobal {
    pub name: String,
    pub group: u32,
    pub binding: u32,
    pub kind: PackedBindingKind,
    /// 頂点バッファ（ランナー管理）かどうか。
    pub reserved: bool,
}

impl PackedBindingKind {
    fn from_address_space(space: &AddressSpace) -> Option<Self> {
        match space {
            AddressSpace::Uniform => Some(Self::Uniform),
            AddressSpace::Storage { access } => Some(Self::Storage {
                read_only: !access.contains(naga::StorageAccess::STORE),
            }),
            _ => None,
        }
    }
}

impl ShaderDefinition {
    /// コンパイル済み WGSL を naga でパースします。
    fn parse_module(&self) -> anyhow::Result<Module> {
        naga::front::wgsl::parse_str(&self.compiled_wgsl).map_err(|e| {
            anyhow::anyhow!(
                "naga parse failed for `{}`:\n{}",
                self.id.full(),
                e.emit_to_string(&self.compiled_wgsl)
            )
        })
    }

    /// シェーダのバインド対象グローバル変数を列挙します。
    ///
    /// バインディングを持たない変数と、バッファでないアドレス空間
    /// （テクスチャ等）は対象外です。戻り値は (group, binding) 順に整列します。
    pub fn bound_globals(&self) -> anyhow::Result<Vec<BoundGlobal>> {
        let module = self.parse_module()?;
        let mut globals = Vec::new();
        for (_, gv) in module.global_variables.iter() {
            let (Some(binding), Some(name)) = (&gv.binding, &gv.name) else {
                continue;
            };
            let Some(kind) = PackedBindingKind::from_address_space(&gv.space) else {
                continue;
            };
            globals.push(BoundGlobal {
                reserved: RESERVED_VERTEX_GLOBALS.contains(&name.as_str()),
                name: name.clone(),
                group: binding.group,
                binding: binding.binding,
                kind,
            });
        }
        globals.sort_by_key(|g| (g.group, g.binding));
        Ok(globals)
    }

    /// 値マップ（キー = グローバル変数名）を全バインディング分のバイト列へ詰めます。
    ///
    /// 予約グローバルは対象外です。それ以外の対象グローバルはすべて値が
    /// 必要で、欠けていればエラーになります。runtime-sized array は
    /// データの要素数 × stride でサイズを決めます。
    pub fn pack_bindings(&self, values: &Map) -> anyhow::Result<Vec<PackedBinding>> {
        let module = self.parse_module()?;
        let mut layouter = naga::proc::Layouter::default();
        layouter
            .update(module.to_ctx())
            .with_context(|| format!("failed to compute layouts for `{}`", self.id.full()))?;
        let packer = Packer {
            module: &module,
            layouter: &layouter,
        };

        let mut bindings = Vec::new();
        for (_, gv) in module.global_variables.iter() {
            let (Some(binding), Some(name)) = (&gv.binding, &gv.name) else {
                continue;
            };
            if RESERVED_VERTEX_GLOBALS.contains(&name.as_str()) {
                continue;
            }
            let Some(kind) = PackedBindingKind::from_address_space(&gv.space) else {
                continue;
            };
            let value = values.get(name.as_str()).with_context(|| {
                format!(
                    "no value supplied for global `{name}` of shader `{}`",
                    self.id.full()
                )
            })?;
            let uniform = matches!(gv.space, AddressSpace::Uniform);
            let size = packer
                .value_size(gv.ty, value)
                .with_context(|| format!("invalid value for global `{name}`"))?;
            let mut bytes = vec![0u8; size];
            packer
                .write_value(gv.ty, value, &mut bytes, 0, uniform)
                .with_context(|| format!("invalid value for global `{name}`"))?;
            bindings.push(PackedBinding {
                group: binding.group,
                binding: binding.binding,
                kind,
                bytes,
            });
        }
        bindings.sort_by_key(|b| (b.group, b.binding));
        Ok(bindings)
    }
}

struct Packer<'a> {
    module: &'a Module,
    layouter: &'a naga::proc::Layouter,
}

impl Packer<'_> {
    fn layout_size(&self, ty: Handle<Type>) -> usize {
        self.layouter[ty].size as usize
    }

    /// 値を含めた型の占有サイズを返します。runtime-sized array だけは
    /// Layouter で決まらないため、データの要素数から計算します。
    fn value_size(&self, ty: Handle<Type>, value: &Dynamic) -> anyhow::Result<usize> {
        match &self.module.types[ty].inner {
            TypeInner::Array {
                size: ArraySize::Dynamic,
                stride,
                ..
            } => {
                let items = as_array(value)?;
                Ok(items.len() * (*stride as usize))
            }
            TypeInner::Struct { members, .. } => {
                // runtime-sized array は構造体の末尾メンバーにだけ現れる。
                if let Some(last) = members.last() {
                    if let TypeInner::Array {
                        size: ArraySize::Dynamic,
                        stride,
                        ..
                    } = &self.module.types[last.ty].inner
                    {
                        let map = as_map(value)?;
                        let member_name = last.name.as_deref().unwrap_or("");
                        let member_value = map
                            .get(member_name)
                            .with_context(|| format!("missing struct member `{member_name}`"))?;
                        let items = as_array(member_value)?;
                        return Ok(last.offset as usize + items.len() * (*stride as usize));
                    }
                }
                Ok(self.layout_size(ty))
            }
            _ => Ok(self.layout_size(ty)),
        }
    }

    fn write_value(
        &self,
        ty: Handle<Type>,
        value: &Dynamic,
        buf: &mut [u8],
        off: usize,
        uniform: bool,
    ) -> anyhow::Result<()> {
        match &self.module.types[ty].inner {
            TypeInner::Scalar(scalar) => write_scalar(scalar.kind, scalar.width, value, buf, off),
            TypeInner::Atomic(scalar) => write_scalar(scalar.kind, scalar.width, value, buf, off),
            TypeInner::Vector { size, scalar } => {
                let items = as_array(value)?;
                let count = *size as usize;
                if items.len() != count {
                    bail!("vector expects {count} elements, got {}", items.len());
                }
                for (i, item) in items.iter().enumerate() {
                    write_scalar(
                        scalar.kind,
                        scalar.width,
                        item,
                        buf,
                        off + i * scalar.width as usize,
                    )?;
                }
                Ok(())
            }
            TypeInner::Matrix {
                columns,
                rows,
                scalar,
            } => {
                let cols = as_array(value)?;
                if cols.len() != *columns as usize {
                    bail!(
                        "matrix expects {} columns, got {}",
                        *columns as usize,
                        cols.len()
                    );
                }
                // 列ストライドは Layouter のサイズ / 列数（列ベクトルの整列込み）。
                let mut stride = self.layout_size(ty) / (*columns as usize).max(1);
                if uniform {
                    stride = align_up(stride, 16);
                }
                for (c, col) in cols.iter().enumerate() {
                    let items = as_array(col)?;
                    if items.len() != *rows as usize {
                        bail!(
                            "matrix column expects {} rows, got {}",
                            *rows as usize,
                            items.len()
                        );
                    }
                    for (r, item) in items.iter().enumerate() {
                        write_scalar(
                            scalar.kind,
                            scalar.width,
                            item,
                            buf,
                            off + c * stride + r * scalar.width as usize,
                        )?;
                    }
                }
                Ok(())
            }
            TypeInner::Struct { members, .. } => {
                let map = as_map(value)?;
                for member in members {
                    let name = member
                        .name
                        .as_deref()
                        .with_context(|| "struct member without a name cannot be packed")?;
                    let member_value = map
                        .get(name)
                        .with_context(|| format!("missing struct member `{name}`"))?;
                    self.write_value(
                        member.ty,
                        member_value,
                        buf,
                        off + member.offset as usize,
                        uniform,
                    )?;
                }
                Ok(())
            }
            TypeInner::Array { base, size, stride } => {
                let items = as_array(value)?;
                if let ArraySize::Constant(count) = size {
                    if items.len() != count.get() as usize {
                        bail!(
                            "array expects {} elements, got {}",
                            count.get(),
                            items.len()
                        );
                    }
                }
                let mut stride = *stride as usize;
                if uniform {
                    // WGSL の uniform レイアウトでは配列要素のストライドを
                    // 16 バイト境界へ切り上げる。
                    stride = align_up(stride, 16);
                }
                for (i, item) in items.iter().enumerate() {
                    self.write_value(*base, item, buf, off + i * stride, uniform)?;
                }
                Ok(())
            }
            other => bail!("unsupported global type for packing: {other:?}"),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/plugin/shader/pack_tests.rs"]
mod tests;

fn as_array(value: &Dynamic) -> anyhow::Result<Vec<Dynamic>> {
    value
        .clone()
        .into_array()
        .map_err(|_| anyhow::anyhow!("expected an array value"))
}

fn as_map(value: &Dynamic) -> anyhow::Result<Map> {
    value
        .clone()
        .try_cast::<Map>()
        .with_context(|| "expected a map value")
}

/// Rhai の数値から WGSL スカラーを書きます。
///
/// Float は Rhai の整数リテラルも受けます（`as_float` は整数に対して
/// 失敗するため、スクリプト側の `1` と `1.0` の書き分けを不要にする）。
fn write_scalar(
    kind: ScalarKind,
    width: u8,
    value: &Dynamic,
    buf: &mut [u8],
    off: usize,
) -> anyhow::Result<()> {
    if width != 4 {
        bail!("only 4-byte scalars are supported, got width {width}");
    }
    let out = buf
        .get_mut(off..off + 4)
        .with_context(|| "scalar write out of bounds")?;
    match kind {
        ScalarKind::Float => {
            let v = value
                .as_float()
                .or_else(|_| value.as_int().map(|i| i as f64))
                .map_err(|_| anyhow::anyhow!("expected a numeric value"))?;
            out.copy_from_slice(&(v as f32).to_le_bytes());
        }
        ScalarKind::Sint => {
            let v = value
                .as_int()
                .map_err(|_| anyhow::anyhow!("expected an integer value"))?;
            let v = i32::try_from(v)
                .map_err(|_| anyhow::anyhow!("integer value {v} is out of i32 range"))?;
            out.copy_from_slice(&v.to_le_bytes());
        }
        ScalarKind::Uint => {
            let v = value
                .as_int()
                .map_err(|_| anyhow::anyhow!("expected an integer value"))?;
            let v = u32::try_from(v)
                .map_err(|_| anyhow::anyhow!("integer value {v} is out of u32 range"))?;
            out.copy_from_slice(&v.to_le_bytes());
        }
        ScalarKind::Bool => {
            let v = value
                .as_bool()
                .map_err(|_| anyhow::anyhow!("expected a boolean value"))?;
            out.copy_from_slice(&(v as u32).to_le_bytes());
        }
        _ => bail!("unsupported scalar kind {kind:?}"),
    }
    Ok(())
}
