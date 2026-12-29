"""Writes `std.rs`, the signatures of the Rust standard library, from its published rustdoc JSON.

    uv run crates/frigg-scip-rust/std/generate.py <directory with core.json, alloc.json and std.json>

The files come from the component `rust-docs-json` of a nightly toolchain. Only the documentation is
read, never the source of the library. Items that are private or unstable are left out, and so are
documentation, bodies, lifetimes, allocators, and implementations that say nothing about a type.

Every item gets one unique name in the root of the file, so a signature names it without a path. The
modules below only re-export those names. `core` and `alloc` are the modules `core_crate` and
`alloc_crate`. They re-export the modules that `std` has from them, such as `core::marker`, and have
their own where `std` declares another one: `core::fmt` is not `std::fmt`.
"""

import json
import pathlib
import sys

CRATES = ("core", "alloc", "std")
SKIPPED_MODULES = {"arch", "simd", "intrinsics", "os", "backtrace", "assert_matches"}
# Implementations of these traits do not change what a name refers to. The resolver takes them for
# granted on types of the standard library.
ASSUMED_TRAITS = {
    "Copy", "Eq", "PartialEq", "Hash", "Debug", "Send", "Sync", "Unpin", "UnwindSafe", "RefUnwindSafe",
    "Sized", "Freeze", "StructuralPartialEq", "UpperHex", "LowerHex", "UpperExp", "LowerExp",
    "Octal", "Binary", "Pointer", "CoerceUnsized", "DispatchFromDyn", "Tuple", "Drop",
    "FusedIterator", "Sum", "Product",
}
OPERATORS = {
    "Add", "Sub", "Mul", "Div", "Rem", "BitAnd", "BitOr", "BitXor", "Shl", "Shr", "AddAssign",
    "SubAssign", "MulAssign", "DivAssign", "RemAssign", "BitAndAssign", "BitOrAssign",
    "BitXorAssign", "ShlAssign", "ShrAssign", "Not", "Neg",
}
KEYWORDS = {"type", "match", "move", "ref", "use", "in", "loop", "where", "as", "impl", "dyn", "fn"}


class Library:
    def __init__(self, directory):
        self.crates = {name: json.loads((directory / f"{name}.json").read_text()) for name in CRATES}
        self.by_path = {}
        for name, crate in self.crates.items():
            for id, summary in crate["paths"].items():
                if summary["crate_id"] == 0 and id in crate["index"]:
                    self.by_path[tuple(summary["path"]), summary["kind"]] = (name, id)
        self.names = {}  # (crate, id) -> unique name
        self.taken = set()
        self.items = []  # (crate, id) in the order they are found
        self.modules = {}
        self.paths = {}  # (crate, id) of a module -> where the file has it

    def item(self, key):
        crate, id = key
        return self.crates[crate]["index"][id]

    def locate(self, crate, id):
        """The crate and id that declare an item, or None for one that is not documented."""
        id = str(id)
        if id in self.crates[crate]["index"]:
            return crate, id
        summary = self.crates[crate]["paths"].get(id)
        return summary and self.by_path.get((tuple(summary["path"]), summary["kind"]))

    def is_public(self, item):
        stability = item.get("stability")
        unstable = stability and stability["level"] == "unstable"
        return item["visibility"] in ("public", "default") and not unstable

    def walk(self, key, path):
        """Collects the public items of a module and what it re-exports."""
        if path in self.modules:
            return
        entries = self.modules[path] = {}
        self.paths.setdefault(key, path)
        module = self.item(key)["inner"]["module"]
        for id in module["items"]:
            self.enter((key[0], str(id)), path, entries, None)

    def enter(self, key, path, entries, rename):
        item = self.item(key)
        if not self.is_public(item):
            return
        kind, inner = next(iter(item["inner"].items()))
        if kind == "use":
            target = inner["id"] is not None and self.locate(key[0], inner["id"])
            if not target:
                return
            if inner["is_glob"]:
                target_kind, target_inner = next(iter(self.item(target)["inner"].items()))
                if target_kind == "module":
                    for id in target_inner["items"]:
                        self.enter((target[0], str(id)), path, entries, None)
                elif target_kind == "enum":
                    entries["*" + self.name(target, path)] = None
            else:
                self.enter(target, path, entries, inner["name"])
            return
        name = rename or item["name"]
        if kind == "module":
            if key in self.paths and path[:1] in (("core_crate",), ("alloc_crate",)):
                entries[name] = "::".join(self.paths[key])
            elif name not in SKIPPED_MODULES and len(path) < 4:
                self.walk(key, path + (name,))
                entries.setdefault(name, None)
        elif kind in ("struct", "enum", "union", "trait", "function", "type_alias", "constant", "static"):
            entries[name] = self.name(key, path)
            # `AtomicBool` is a stable name for `Atomic<bool>`, which is not stable itself.
            target = kind == "type_alias" and inner["type"].get("resolved_path")
            target = target and self.locate(key[0], target["id"])
            if target:
                self.name(target, path)
        elif kind == "variant":
            # The prelude re-exports `Some`, `None`, `Ok` and `Err`.
            summary = self.crates[key[0]]["paths"].get(key[1])
            enum = summary and self.by_path.get((tuple(summary["path"][:-1]), "enum"))
            if enum:
                entries[name] = f"{self.name(enum, path)}::{item['name']}"

    def name(self, key, path):
        if key not in self.names:
            name = self.item(key)["name"]
            unique = name
            if unique in self.taken or unique in KEYWORDS:
                unique = "_".join((*path[-1:], name))
            while unique in self.taken:
                unique += "_"
            self.taken.add(unique)
            self.names[key] = unique
            self.items.append(key)
        return self.names[key]


class Printer:
    def __init__(self, library):
        self.library = library
        self.crate = None
        self.allocators = set()

    # Types

    def path(self, path, args_of=None):
        key = self.library.locate(self.crate, path["id"])
        if not key or key not in self.library.names:
            return None
        return self.library.names[key] + self.arguments(path["args"])

    def has_parameters(self, trait):
        declared = self.library.item(self.library.locate(self.crate, trait["id"]))
        parameters = declared["inner"]["trait"]["generics"]["params"]
        kinds = [parameter["kind"].get("type") for parameter in parameters]
        return any(kind and not kind["default"] for kind in kinds)

    def arguments(self, args):
        if not args:
            return ""
        if "parenthesized" in args:
            inputs = [self.type(input) for input in args["parenthesized"]["inputs"]]
            output = args["parenthesized"]["output"]
            return f"({', '.join(inputs)})" + (f" -> {self.type(output)}" if output else "")
        if "angle_bracketed" not in args:
            return ""
        written = []
        for arg in args["angle_bracketed"]["args"]:
            if "type" in arg:
                if arg["type"].get("generic") in self.allocators:
                    continue
                text = self.type(arg["type"])
                if text != "Global":
                    written.append(text)
            elif "const" in arg:
                written.append(self.constant(arg["const"]["expr"]))
        for constraint in args["angle_bracketed"]["constraints"]:
            binding = constraint["binding"]
            if "equality" in binding and "type" in binding["equality"]:
                written.append(f"{constraint['name']}={self.type(binding['equality']['type'])}")
            elif "constraint" in binding:
                bounds = self.bounds(binding["constraint"])
                if bounds:
                    written.append(f"{constraint['name']}: {bounds}")
        return f"<{', '.join(written)}>" if written else ""

    @staticmethod
    def constant(text):
        return text if text.isidentifier() or text.isdigit() else "0"

    def type(self, type):
        if not isinstance(type, dict):
            return "_"
        kind, inner = next(iter(type.items()))
        match kind:
            case "resolved_path":
                return self.path(inner) or "Hidden"
            case "generic":
                return inner
            case "primitive":
                return {"never": "!", "unit": "()"}.get(inner, inner)
            case "borrowed_ref":
                return f"&{'mut ' if inner['is_mutable'] else ''}{self.type(inner['type'])}"
            case "raw_pointer":
                return f"*{'mut' if inner['is_mutable'] else 'const'} {self.type(inner['type'])}"
            case "slice":
                return f"[{self.type(inner)}]"
            case "array":
                return f"[{self.type(inner['type'])}; {self.constant(inner['len'])}]"
            case "tuple":
                parts = [self.type(part) for part in inner]
                return f"({parts[0]},)" if len(parts) == 1 else f"({', '.join(parts)})"
            case "function_pointer":
                inputs = [self.type(input) for _, input in inner["sig"]["inputs"]]
                output = inner["sig"]["output"]
                return f"fn({', '.join(inputs)})" + (f" -> {self.type(output)}" if output else "")
            case "impl_trait":
                return f"impl {self.bounds(inner) or 'Sized'}"
            case "dyn_trait":
                traits = [self.path(each["trait"]) for each in inner["traits"]]
                traits = [each for each in traits if each]
                return f"(dyn {traits[0]})" if traits else "Hidden"
            case "qualified_path":
                own = self.type(inner["self_type"])
                if inner["trait"] is None:
                    return f"{own}::{inner['name']}"
                through = self.path(inner["trait"])
                # The documentation leaves out arguments that are `Self`.
                if through and not inner["trait"]["args"] and self.has_parameters(inner["trait"]):
                    through += "<Self>"
                return f"<{own} as {through}>::{inner['name']}" if through else "Hidden"
        return "Hidden"

    def bounds(self, bounds):
        written = []
        for bound in bounds:
            trait = bound.get("trait_bound")
            if not trait or trait["modifier"] == "maybe":
                continue
            text = self.path(trait["trait"])
            if text and text not in ASSUMED_TRAITS:
                written.append(text)
        return " + ".join(written)

    def has_hidden_bound(self, generics, name):
        """Whether a parameter needs a private trait. Without it, an impl would fit every type."""
        bounds = [
            bound
            for parameter in generics["params"] if parameter["name"] == name
            for bound in parameter["kind"]["type"]["bounds"]
        ] + [
            bound
            for predicate in generics["where_predicates"]
            if predicate.get("bound_predicate", {}).get("type") == {"generic": name}
            for bound in predicate["bound_predicate"]["bounds"]
        ]
        traits = [bound["trait_bound"]["trait"] for bound in bounds if "trait_bound" in bound]
        return not all(self.path(trait) for trait in traits)

    def generics(self, generics):
        parameters = []
        for predicate in generics["where_predicates"]:
            bound = predicate.get("bound_predicate")
            if bound and "Allocator" in str(bound["bounds"]) and "generic" in bound["type"]:
                self.allocators.add(bound["type"]["generic"])
        for parameter in generics["params"]:
            kind, inner = next(iter(parameter["kind"].items()))
            if kind == "const":
                parameters.append(f"const {parameter['name']}: usize")
            elif kind == "type" and not inner["is_synthetic"]:
                if "Allocator" in str(inner["bounds"]):
                    self.allocators.add(parameter["name"])
                if parameter["name"] in self.allocators:
                    continue
                bounds = self.bounds(inner["bounds"])
                default = inner["default"] and self.type(inner["default"])
                parameters.append(
                    parameter["name"]
                    + (f": {bounds}" if bounds else "")
                    + (f" = {default}" if default and default != "Hidden" else "")
                )
        predicates = []
        for predicate in generics["where_predicates"]:
            bound = predicate.get("bound_predicate")
            if bound:
                bounds = self.bounds(bound["bounds"])
                if bounds and bound["type"].get("generic") not in self.allocators:
                    predicates.append(f"{self.type(bound['type'])}: {bounds}")
        return (
            f"<{', '.join(parameters)}>" if parameters else "",
            f" where {', '.join(predicates)}" if predicates else "",
        )

    # Items

    def function(self, item, name=None):
        function = item["inner"]["function"]
        outer = set(self.allocators)
        generics, where = self.generics(function["generics"])
        inputs = []
        for argument, type in function["sig"]["inputs"]:
            if argument == "self":
                by_ref = type.get("borrowed_ref")
                if type == {"generic": "Self"}:
                    inputs.append("self")
                    continue
                if by_ref and by_ref["type"] == {"generic": "Self"}:
                    inputs.append("&mut self" if by_ref["is_mutable"] else "&self")
                    continue
                inputs.append(f"self: {self.type(type)}")
            else:
                inputs.append(f"_: {self.type(type)}")
        output = function["sig"]["output"]
        result = f" -> {self.type(output)}" if output else ""
        self.allocators = outer
        return f"fn {name or item['name']}{generics}({', '.join(inputs)}){result}{where};"

    def members(self, ids, only_types):
        for id in ids:
            item = self.library.item((self.crate, str(id)))
            if not self.library.is_public(item):
                continue
            kind, inner = next(iter(item["inner"].items()))
            if kind == "assoc_type":
                bounds = self.bounds(inner["bounds"])
                generics, _ = self.generics(inner["generics"])
                value = inner["type"] and self.type(inner["type"])
                if value or not only_types:
                    written = f" = {value}" if value else f": {bounds}" if bounds else ""
                    yield f"type {item['name']}{generics}{written};"
            elif only_types:
                continue
            elif kind == "function":
                yield self.function(item)
            elif kind == "assoc_const":
                yield f"const {item['name']}: {self.type(inner['type'])};"

    def declaration(self, key):
        self.crate = key[0]
        self.allocators = set()
        item = self.library.item(key)
        name = self.library.names[key]
        kind, inner = next(iter(item["inner"].items()))
        if kind == "function":
            return self.function(item, name)
        if kind in ("constant", "static"):
            return f"{'const' if kind == 'constant' else 'static'} {name}: {self.type(inner['type'])};"
        generics, where = self.generics(inner["generics"])
        if kind == "type_alias":
            return f"type {name}{generics} = {self.type(inner['type'])};"
        if kind == "trait":
            bounds = self.bounds(inner["bounds"])
            members = " ".join(self.members(inner["items"], False))
            return f"trait {name}{generics}{': ' + bounds if bounds else ''}{where} {{ {members} }}"
        if kind == "enum":
            variants = [self.variant((self.crate, str(id))) for id in inner["variants"]]
            return f"enum {name}{generics} {{ {', '.join(variants)} }}"
        if kind == "struct" and "tuple" in inner["kind"]:
            return f"struct {name}{generics}({', '.join(self.tuple_fields(inner['kind']['tuple']))});"
        fields = inner["kind"].get("plain", {}).get("fields", []) if kind == "struct" and isinstance(
            inner["kind"], dict) else inner.get("fields", [])
        return f"struct {name}{generics} {{ {', '.join(self.fields(fields))} }}"

    def fields(self, ids):
        for id in ids:
            field = self.library.item((self.crate, str(id)))
            if self.library.is_public(field):
                yield f"{field['name']}: {self.type(field['inner']['struct_field'])}"

    def tuple_fields(self, ids):
        for id in ids:
            field = id is not None and self.library.item((self.crate, str(id)))
            shown = field and self.library.is_public(field)
            yield self.type(field["inner"]["struct_field"]) if shown else "Hidden"

    def variant(self, key):
        item = self.library.item(key)
        kind = item["inner"]["variant"]["kind"]
        if "tuple" in kind:
            return f"{item['name']}({', '.join(self.tuple_fields(kind['tuple']))})"
        if "struct" in kind:
            return f"{item['name']} {{ {', '.join(self.fields(kind['struct']['fields']))} }}"
        return item["name"]

    def implementation(self, key):
        self.crate = key[0]
        self.allocators = set()
        item = self.library.item(key)
        inner = item["inner"]["impl"]
        if inner["is_synthetic"] or inner["blanket_impl"] or inner["is_negative"]:
            return None
        # The documentation of `std` repeats what `core` implements for primitive types.
        if item["crate_id"] != 0:
            return None
        trait = inner["trait"]
        # An impl without a trait inherits its stability from a module that can be private. Then its
        # members say what is stable.
        if trait is not None and not self.library.is_public(item):
            return None
        generics, where = self.generics(inner["generics"])
        implementing = self.type(inner["for"])
        if implementing in self.allocators or "Hidden" in implementing or "Simd" in implementing:
            return None
        if "generic" in inner["for"] and self.has_hidden_bound(inner["generics"], implementing):
            return None
        if trait is None:
            members = " ".join(self.members(inner["items"], False))
            return members and f"impl{generics} {implementing}{where} {{ {members} }}"
        name = self.path(trait)
        base = name and name.split("<")[0]
        is_primitive = "primitive" in str(inner["for"]) and implementing.lstrip("&") in PRIMITIVES
        if not name or base in ASSUMED_TRAITS or "Hidden" in name:
            return None
        if base in OPERATORS and implementing.lstrip("&").startswith(("Wrapping", "Saturating")):
            return None
        # The resolver knows the operators of numbers, and conversions between them lead nowhere.
        converted = name[name.find("<") + 1:-1] if "<" in name else ""
        if is_primitive and (base in OPERATORS or base in ("From", "TryFrom") and converted in PRIMITIVES):
            return None
        members = " ".join(self.members(inner["items"], True))
        return f"impl{generics} {name} for {implementing}{where} {{ {members} }}"


PRIMITIVES = {
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64", "f16", "f128", "bool", "char", "!", "()",
}


def main():
    directory = pathlib.Path(sys.argv[1])
    library = Library(directory)
    root = ("std", str(library.crates["std"]["root"]))
    library.walk(root, ())
    for name in ("core", "alloc"):
        library.walk((name, str(library.crates[name]["root"])), (f"{name}_crate",))
        library.modules[()][f"{name}_crate"] = None
    printer = Printer(library)
    version = library.crates["std"]["crate_version"].split()
    lines = [
        f"// Signatures of the Rust standard library {version[0]} ({version[-1].rstrip(')')}), made by generate.py",
        "// from its published documentation. MIT OR Apache-2.0, (c) The Rust Project Contributors.",
        "struct Hidden;",
    ]
    lines += [printer.declaration(key) for key in library.items]
    written = set()
    for crate_name, crate in library.crates.items():
        for id, item in crate["index"].items():
            if "impl" in item["inner"]:
                text = printer.implementation((crate_name, id))
                if text and text not in written:
                    written.add(text)
                    lines.append(text)
    for path, entries in library.modules.items():
        if not path:
            continue
        lines.append(f"// {'::'.join(path)}")
    lines.append(module_text(library, ()))
    out = pathlib.Path(__file__).with_name("std.rs")
    out.write_text("\n".join(lines) + "\n")
    print(f"{len(library.items)} items, {len(written)} implementations, {out.stat().st_size} bytes")


def module_text(library, path):
    parts = []
    for name, unique in library.modules[path].items():
        if name.startswith("*"):
            parts.append(f"pub use crate::{name[1:]}::*;")
        elif unique is None:
            parts.append(f"pub mod {name} {{ {module_text(library, path + (name,))} }}")
        elif path or unique != name:
            parts.append(f"pub use crate::{unique}{'' if unique == name else ' as ' + name};")
    return "\n".join(parts) if not path else " ".join(parts)


main()
