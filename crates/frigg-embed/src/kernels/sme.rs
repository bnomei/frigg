//! Matrix products on the matrix unit of Apple M4 and later chips, which Arm calls SME2.
//!
//! One instruction multiplies 16 rows with 16 columns and adds all 256 products to a tile. The unit
//! has four tiles, so 32 rows and 32 columns are in work at a time. All cores share the unit, and
//! one of them can keep it busy.
//!
//! This is assembly because Rust has no stable intrinsics for it, and because the compiler must not
//! put its own vector instructions between `smstart` and `smstop`.

use std::arch::asm;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::mem::MaybeUninit;

use super::{Kernels, Rows, aarch64};

/// Values of one vector.
const LANES: usize = 16;
/// Rows, and also columns, that the four tiles hold.
const TILE: usize = 2 * LANES;
/// The longest side that both matrices can share. Texts have at most this many ids.
const DEPTH: usize = 512;

pub(super) const SME2: Kernels = Kernels {
    panel: TILE,
    one_for_all_cores: true,
    multiply,
    ..aarch64::NEON
};

unsafe extern "C" {
    fn sysctlbyname(
        name: *const c_char,
        value: *mut c_void,
        length: *mut usize,
        new_value: *mut c_void,
        new_length: usize,
    ) -> c_int;
}

/// Whether this CPU has SME2 with the vector length that [`multiply`] is written for.
pub(super) fn is_supported() -> bool {
    let read = |name: &CStr| {
        let (mut value, mut length) = (0_i32, size_of::<i32>());
        // SAFETY: the name ends with a zero, and `length` says how much `value` can take.
        let result = unsafe {
            sysctlbyname(
                name.as_ptr(),
                (&raw mut value).cast(),
                &raw mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        (result == 0 && length == size_of::<i32>()).then_some(value)
    };
    read(c"hw.optional.arm.FEAT_SME2") == Some(1)
        && read(c"hw.optional.arm.sme_max_svl_b") == Some((LANES * size_of::<f32>()) as i32)
}

/// Columns of up to 32 rows: first those of the rows 0 to 15, then those of the others.
#[repr(align(64))]
struct Columns([[MaybeUninit<f32>; DEPTH * LANES]; 2]);

/// See [`Kernels::multiply`], which checks the lengths.
unsafe fn multiply(
    rows: usize,
    depth: usize,
    left: Rows,
    right: &[f32],
    out: &mut [f32],
    out_stride: usize,
    columns: usize,
) {
    assert!(depth <= DEPTH && columns.is_multiple_of(TILE));
    let mut buffer = Columns([[MaybeUninit::uninit(); DEPTH * LANES]; 2]);
    let [first, second] = &mut buffer.0;
    for row in (0..rows).step_by(TILE) {
        let height = (rows - row).min(TILE);
        // SAFETY: the rows from `row` on and all columns lie inside `left`, `right` and `out`. The
        // buffer has room for `depth` columns of 32 rows. All registers that the code changes are
        // named, and nothing else in this process uses the tiles.
        unsafe {
            asm!(
                ".arch_extension sme2",
                "smstart",
                "ptrue p0.s",
                "ptrue pn8.s",
                // p1 and p2 select the rows that exist, below and from 16.
                "whilelt p1.s, xzr, {rows}",
                "whilelt p2.s, {lanes}, {rows}",

                // Turn the rows of `left` into columns, 16 × 16 values at a time.
                "2:",
                "mov {at}, xzr",
                "3:",
                "whilelt p3.s, {at}, {depth}",
                "add {from}, {left}, {at}, lsl #2",
                "mov w12, wzr",
                "4:",
                "ld1w {{za0h.s[w12, 0]}}, p3/z, [{from}]",
                "add {from}, {from}, {left_stride}",
                "add w12, w12, #1",
                "cmp x12, {count}",
                "b.lo 4b",
                "add {to}, {buffer}, {at}, lsl #6",
                "mov w12, wzr",
                "5:",
                "mova {{z0.s-z3.s}}, za0v.s[w12, 0:3]",
                "st1w {{z0.s-z3.s}}, pn8, [{to}]",
                "add {to}, {to}, #256",
                "add w12, w12, #4",
                "cmp w12, #16",
                "b.lo 5b",
                "add {at}, {at}, #16",
                "cmp {at}, {depth}",
                "b.lo 3b",
                // The same for the rows from 16 on, if there are any.
                "cbz {rest}, 6f",
                "add {left}, {left}, {left_stride}, lsl #4",
                "mov {buffer}, {second}",
                "mov {count}, {rest}",
                "mov {rest}, xzr",
                "b 2b",
                "6:",

                // For each panel of 32 columns: load the sums, add all products, store the sums.
                "7:",
                "mov {at}, {out}",
                "mov {from}, xzr",
                "20:",
                "and w12, {from:w}, #15",
                "cmp {from}, #16",
                "b.hs 21f",
                "ld1w {{za0h.s[w12, 0]}}, p0/z, [{at}]",
                "ld1w {{za1h.s[w12, 0]}}, p0/z, [{at}, {lanes}, lsl #2]",
                "b 22f",
                "21:",
                "ld1w {{za2h.s[w12, 0]}}, p0/z, [{at}]",
                "ld1w {{za3h.s[w12, 0]}}, p0/z, [{at}, {lanes}, lsl #2]",
                "22:",
                "add {at}, {at}, {out_stride}",
                "add {from}, {from}, #1",
                "cmp {from}, {rows}",
                "b.lo 20b",

                "mov {from}, {first}",
                "mov {to}, {second}",
                "subs {at}, {depth}, #4",
                "b.lo 24f",
                "23:",
                "ld1w {{z0.s-z3.s}}, pn8/z, [{from}]",
                "ld1w {{z4.s-z7.s}}, pn8/z, [{to}]",
                "ld1w {{z16.s-z19.s}}, pn8/z, [{right}]",
                "ld1w {{z20.s-z23.s}}, pn8/z, [{right}, #4, mul vl]",
                "fmopa za0.s, p1/m, p0/m, z0.s, z16.s",
                "fmopa za1.s, p1/m, p0/m, z0.s, z17.s",
                "fmopa za2.s, p2/m, p0/m, z4.s, z16.s",
                "fmopa za3.s, p2/m, p0/m, z4.s, z17.s",
                "fmopa za0.s, p1/m, p0/m, z1.s, z18.s",
                "fmopa za1.s, p1/m, p0/m, z1.s, z19.s",
                "fmopa za2.s, p2/m, p0/m, z5.s, z18.s",
                "fmopa za3.s, p2/m, p0/m, z5.s, z19.s",
                "fmopa za0.s, p1/m, p0/m, z2.s, z20.s",
                "fmopa za1.s, p1/m, p0/m, z2.s, z21.s",
                "fmopa za2.s, p2/m, p0/m, z6.s, z20.s",
                "fmopa za3.s, p2/m, p0/m, z6.s, z21.s",
                "fmopa za0.s, p1/m, p0/m, z3.s, z22.s",
                "fmopa za1.s, p1/m, p0/m, z3.s, z23.s",
                "fmopa za2.s, p2/m, p0/m, z7.s, z22.s",
                "fmopa za3.s, p2/m, p0/m, z7.s, z23.s",
                "add {from}, {from}, #256",
                "add {to}, {to}, #256",
                "add {right}, {right}, #512",
                "subs {at}, {at}, #4",
                "b.hs 23b",
                "24:",
                "adds {at}, {at}, #4",
                "b.eq 26f",
                "25:",
                "ld1w {{z0.s}}, p0/z, [{from}]",
                "ld1w {{z4.s}}, p0/z, [{to}]",
                "ld1w {{z16.s-z17.s}}, pn8/z, [{right}]",
                "fmopa za0.s, p1/m, p0/m, z0.s, z16.s",
                "fmopa za1.s, p1/m, p0/m, z0.s, z17.s",
                "fmopa za2.s, p2/m, p0/m, z4.s, z16.s",
                "fmopa za3.s, p2/m, p0/m, z4.s, z17.s",
                "add {from}, {from}, #64",
                "add {to}, {to}, #64",
                "add {right}, {right}, #128",
                "subs {at}, {at}, #1",
                "b.ne 25b",
                "26:",

                "mov {at}, {out}",
                "mov {from}, xzr",
                "27:",
                "and w12, {from:w}, #15",
                "cmp {from}, #16",
                "b.hs 28f",
                "st1w {{za0h.s[w12, 0]}}, p0, [{at}]",
                "st1w {{za1h.s[w12, 0]}}, p0, [{at}, {lanes}, lsl #2]",
                "b 29f",
                "28:",
                "st1w {{za2h.s[w12, 0]}}, p0, [{at}]",
                "st1w {{za3h.s[w12, 0]}}, p0, [{at}, {lanes}, lsl #2]",
                "29:",
                "add {at}, {at}, {out_stride}",
                "add {from}, {from}, #1",
                "cmp {from}, {rows}",
                "b.lo 27b",
                "add {out}, {out}, #128",
                "subs {columns}, {columns}, #32",
                "b.ne 7b",
                "smstop",
                rows = in(reg) height,
                depth = in(reg) depth,
                lanes = in(reg) LANES,
                left = inout(reg) left.values.as_ptr().add(row * left.stride) => _,
                left_stride = in(reg) left.stride * size_of::<f32>(),
                right = inout(reg) right.as_ptr() => _,
                out = inout(reg) out.as_mut_ptr().add(row * out_stride) => _,
                out_stride = in(reg) out_stride * size_of::<f32>(),
                columns = inout(reg) columns => _,
                first = in(reg) first.as_mut_ptr(),
                second = in(reg) second.as_mut_ptr(),
                buffer = inout(reg) first.as_mut_ptr() => _,
                count = inout(reg) height.min(LANES) => _,
                rest = inout(reg) height.saturating_sub(LANES) => _,
                at = out(reg) _,
                from = out(reg) _,
                to = out(reg) _,
                out("x12") _,
                out("p0") _, out("p1") _, out("p2") _, out("p3") _, out("p4") _, out("p5") _,
                out("p6") _, out("p7") _, out("p8") _, out("p9") _, out("p10") _, out("p11") _,
                out("p12") _, out("p13") _, out("p14") _, out("p15") _, out("ffr") _,
                out("v0") _, out("v1") _, out("v2") _, out("v3") _, out("v4") _, out("v5") _,
                out("v6") _, out("v7") _, out("v8") _, out("v9") _, out("v10") _, out("v11") _,
                out("v12") _, out("v13") _, out("v14") _, out("v15") _, out("v16") _,
                out("v17") _, out("v18") _, out("v19") _, out("v20") _, out("v21") _,
                out("v22") _, out("v23") _, out("v24") _, out("v25") _, out("v26") _,
                out("v27") _, out("v28") _, out("v29") _, out("v30") _, out("v31") _,
                options(nostack),
            );
        }
    }
}
