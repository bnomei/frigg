//! Goose built-ins and their result types (specification §12). Unlike bundled
//! library functions, compiler-supplied calls have no source signature to resolve.

use crate::types::{ListKind, Type};

/// Project overloads cannot replace these calls on array receivers.
const OF_ARRAYS: &[&str] = &[
    "alloc_index",
    "alloc_ref",
    "alloc_slice",
    "append",
    "bytes_of",
    "check_length",
    "chunk",
    "chunk_at",
    "clear",
    "format",
    "free",
    "free_slice",
    "index_of",
    "move_from",
    "pop",
    "pop_n",
    "push",
    "range_index",
    "realloc_slice",
    "resize",
    "to_bytes",
];

const OTHERS: &[&str] = &[
    "abort",
    "assert",
    "copy",
    "default",
    "embed_file",
    "embed_shader",
    "exit",
    "from_bytes",
    "hardware_threads",
    "print",
    "qget",
    "qlimit",
    "qpoll",
    "qput",
    "replace",
    "result",
    "resume",
    "src_file",
    "src_line",
    "str",
    "take",
    "thread_spawn",
    "thread_spawn_contained",
    "thread_wait",
];

/// A built-in name alone does not rule out a project overload.
pub fn is_function(name: &str) -> bool {
    is_of_arrays(name) || OTHERS.contains(&name)
}

pub fn is_of_arrays(name: &str) -> bool {
    OF_ARRAYS.contains(&name)
}

pub fn is_property(name: &str) -> bool {
    matches!(name, "len" | "cap")
}

/// An empty list means no result types are modeled for this call.
pub fn results(name: &str, types: &[Type], arguments: &[Type]) -> Vec<Type> {
    let written = || types.first().cloned().unwrap_or(Type::Unknown);
    let list = || arguments.first().map_or(Type::Unknown, Type::element);
    match name {
        "str" => vec![Type::bytes(ListKind::Growing)],
        "to_bytes" if arguments.len() == 1 => vec![Type::bytes(ListKind::Growing)],
        "bytes_of" | "embed_file" | "embed_shader" | "src_file" => {
            vec![Type::bytes(ListKind::Slice)]
        }
        "alloc_index"
        | "check_length"
        | "hardware_threads"
        | "index_of"
        | "range_index"
        | "src_line"
        | "thread_spawn"
        | "thread_spawn_contained" => vec![Type::I64],
        "qput" | "thread_wait" => vec![Type::BOOL],
        "default" => vec![written()],
        "from_bytes" | "qget" | "qpoll" => vec![written(), Type::BOOL],
        "copy" | "replace" | "take" => {
            let value = arguments.first().map(Type::target);
            value.cloned().map(Type::stored).into_iter().collect()
        }
        "alloc_slice" | "chunk" | "chunk_at" | "realloc_slice" => match list() {
            Type::Unknown => vec![Type::Unknown],
            element => vec![Type::list(ListKind::Slice, element)],
        },
        "pop" => vec![list()],
        "alloc_ref" | "push" => vec![list().reference()],
        _ => Vec::new(),
    }
}
