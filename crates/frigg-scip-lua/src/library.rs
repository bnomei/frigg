//! The names of the standard library, from the reference manuals of Lua 5.1 to 5.5 and LuaJIT.

/// Functions whose results say something about the code around.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Known {
    Assert,
    Insert,
    Next,
    Pairs,
    ProtectedCall,
    RawGet,
    Remove,
    Require,
    Metatable,
    SetMetatable,
    Unpack,
    /// Something without fields.
    Plain,
    Text,
    Other,
}

const TABLES: &[(&str, &[&str])] = &[
    (
        "",
        &[
            "assert",
            "collectgarbage",
            "dofile",
            "error",
            "gcinfo",
            "getfenv",
            "getmetatable",
            "ipairs",
            "load",
            "loadfile",
            "loadstring",
            "module",
            "newproxy",
            "next",
            "pairs",
            "pcall",
            "print",
            "rawequal",
            "rawget",
            "rawlen",
            "rawset",
            "require",
            "select",
            "setfenv",
            "setmetatable",
            "tonumber",
            "tostring",
            "type",
            "unpack",
            "warn",
            "xpcall",
            "arg",
            "_VERSION",
        ],
    ),
    (
        "bit",
        &[
            "arshift", "band", "bnot", "bor", "bswap", "bxor", "lshift", "rol", "ror", "rshift",
            "tobit", "tohex",
        ],
    ),
    (
        "bit32",
        &[
            "arshift", "band", "bnot", "bor", "btest", "bxor", "extract", "lrotate", "lshift",
            "replace", "rrotate", "rshift",
        ],
    ),
    (
        "coroutine",
        &[
            "close",
            "create",
            "isyieldable",
            "resume",
            "running",
            "status",
            "wrap",
            "yield",
        ],
    ),
    (
        "debug",
        &[
            "debug",
            "getfenv",
            "gethook",
            "getinfo",
            "getlocal",
            "getmetatable",
            "getregistry",
            "getupvalue",
            "getuservalue",
            "setcstacklimit",
            "setfenv",
            "sethook",
            "setlocal",
            "setmetatable",
            "setupvalue",
            "setuservalue",
            "traceback",
            "upvalueid",
            "upvaluejoin",
        ],
    ),
    (
        "io",
        &[
            "close", "flush", "input", "lines", "open", "output", "popen", "read", "stderr",
            "stdin", "stdout", "tmpfile", "type", "write",
        ],
    ),
    (
        "jit",
        &[
            "arch",
            "flush",
            "off",
            "on",
            "opt",
            "os",
            "status",
            "util",
            "version",
            "version_num",
        ],
    ),
    (
        "math",
        &[
            "abs",
            "acos",
            "asin",
            "atan",
            "atan2",
            "ceil",
            "cos",
            "cosh",
            "deg",
            "exp",
            "floor",
            "fmod",
            "frexp",
            "huge",
            "ldexp",
            "log",
            "log10",
            "max",
            "maxinteger",
            "min",
            "mininteger",
            "mod",
            "modf",
            "pi",
            "pow",
            "rad",
            "random",
            "randomseed",
            "sin",
            "sinh",
            "sqrt",
            "tan",
            "tanh",
            "tointeger",
            "type",
            "ult",
        ],
    ),
    (
        "os",
        &[
            "clock",
            "date",
            "difftime",
            "execute",
            "exit",
            "getenv",
            "remove",
            "rename",
            "setlocale",
            "time",
            "tmpname",
        ],
    ),
    (
        "package",
        &[
            "config",
            "cpath",
            "loaded",
            "loaders",
            "loadlib",
            "path",
            "preload",
            "searchers",
            "searchpath",
            "seeall",
        ],
    ),
    (
        "string",
        &[
            "byte", "char", "dump", "find", "format", "gfind", "gmatch", "gsub", "len", "lower",
            "match", "pack", "packsize", "rep", "reverse", "sub", "unpack", "upper",
        ],
    ),
    (
        "table",
        &[
            "clear", "concat", "create", "foreach", "foreachi", "getn", "insert", "maxn", "move",
            "new", "pack", "remove", "setn", "sort", "unpack",
        ],
    ),
    (
        "utf8",
        &["char", "charpattern", "codepoint", "codes", "len", "offset"],
    ),
];

/// All tables with their names, which are fields of the table with the name before them.
pub(crate) fn tables() -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    TABLES.iter().copied()
}

/// What is known about a function of a table. The table of global functions has no name.
pub(crate) fn known(table: &str, name: &str) -> Known {
    match (table, name) {
        ("", "assert") => Known::Assert,
        ("", "next") => Known::Next,
        ("", "pairs" | "ipairs") => Known::Pairs,
        ("", "pcall" | "xpcall") => Known::ProtectedCall,
        ("", "rawget") => Known::RawGet,
        ("", "require") => Known::Require,
        ("", "getmetatable") => Known::Metatable,
        ("", "setmetatable") => Known::SetMetatable,
        ("", "unpack") | ("table", "unpack") => Known::Unpack,
        ("table", "insert") => Known::Insert,
        ("table", "remove") => Known::Remove,
        ("", "tostring" | "type") | ("os", "getenv" | "tmpname" | "date") => Known::Text,
        ("string", "format" | "gsub" | "lower" | "rep" | "reverse" | "sub" | "upper" | "char") => {
            Known::Text
        }
        ("table", "concat") => Known::Text,
        ("", "tonumber" | "rawequal" | "rawlen" | "print" | "error") | ("math" | "bit", _) => {
            Known::Plain
        }
        ("table", "sort" | "maxn" | "getn") | ("string", "len" | "byte" | "find") => Known::Plain,
        _ => Known::Other,
    }
}
