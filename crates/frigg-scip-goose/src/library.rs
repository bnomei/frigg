//! The standard library of Goose, which `update-library.sh` copies from the compiler.

pub const FILES: &[(&str, &str)] = &[
    (
        "<library>/base64.goose",
        include_str!("../library/base64.goose"),
    ),
    (
        "<library>/binary.goose",
        include_str!("../library/binary.goose"),
    ),
    ("<library>/csv.goose", include_str!("../library/csv.goose")),
    (
        "<library>/dictionary.goose",
        include_str!("../library/dictionary.goose"),
    ),
    (
        "<library>/exception.goose",
        include_str!("../library/exception.goose"),
    ),
    ("<library>/ffi.goose", include_str!("../library/ffi.goose")),
    (
        "<library>/json.goose",
        include_str!("../library/json.goose"),
    ),
    ("<library>/mat.goose", include_str!("../library/mat.goose")),
    (
        "<library>/math.goose",
        include_str!("../library/math.goose"),
    ),
    ("<library>/os.goose", include_str!("../library/os.goose")),
    (
        "<library>/path.goose",
        include_str!("../library/path.goose"),
    ),
    (
        "<library>/quat.goose",
        include_str!("../library/quat.goose"),
    ),
    (
        "<library>/regex.goose",
        include_str!("../library/regex.goose"),
    ),
    (
        "<library>/slice_pool.goose",
        include_str!("../library/slice_pool.goose"),
    ),
    (
        "<library>/slice_pool_internal.goose",
        include_str!("../library/slice_pool_internal.goose"),
    ),
    (
        "<library>/slot_pool.goose",
        include_str!("../library/slot_pool.goose"),
    ),
    ("<library>/std.goose", include_str!("../library/std.goose")),
    (
        "<library>/time.goose",
        include_str!("../library/time.goose"),
    ),
    ("<library>/vec.goose", include_str!("../library/vec.goose")),
];
