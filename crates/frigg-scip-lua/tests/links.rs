//! Lua link targets, open names and implicit calls across modules and incremental edits.

use std::fmt::Write;

use frigg_scip::OUTSIDE_PREFIX;
use frigg_scip::check::{self, Run, Texts, run};
use frigg_scip_lua::Lua;

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

fn resolve(files: &[(&str, &str)]) -> Run {
    let run = run(&Lua, &texts(files), None);
    assert_eq!(run.summary.unfinished, 0);
    run
}

/// Groups nonlocal project links by line. `=` marks definitions and `?` marks open names;
/// external symbols are omitted.
fn names(run: &Run, path: &str) -> String {
    let document = &run.documents[path];
    let mut out = String::new();
    let mut last = 0;
    for occurrence in document.occurrences.iter().skip(1) {
        let symbol = document.symbols[occurrence.symbol as usize].as_str();
        if symbol.starts_with("local ") || symbol.starts_with(OUTSIDE_PREFIX) {
            continue;
        }
        let line = occurrence.place.start_line + 1;
        if line != last {
            let _ = write!(out, "\n{line}:");
            last = line;
        }
        let symbol = match symbol.strip_prefix("frigg open lua . ") {
            Some(name) => format!("?{}", name.trim_end_matches('.')),
            None => symbol.trim_start_matches("frigg lua . . ").replace('`', ""),
        };
        let equals = if occurrence.is_definition { "=" } else { "" };
        let _ = write!(out, " {equals}{symbol}");
    }
    out.trim().to_owned()
}

#[test]
fn modules_lead_to_their_files() {
    let run = resolve(&[
        (
            "lua/app/util.lua",
            "local M = {}\nfunction M.trim(text) end\nM.size = 1\nreturn M\n",
        ),
        (
            "lua/app/init.lua",
            "return { util = require('app.util') }\n",
        ),
        (
            "lua/main.lua",
            "local util = require('app.util')\nutil.trim(util.size)\nrequire('app').util.trim()\nrequire('socket').bind()\nlocal ok, again = pcall(require, 'app.util')\nagain.trim()\nutil.missing()\n",
        ),
    ]);
    assert_eq!(
        names(&run, "lua/main.lua"),
        "\
1: lua/app/util.lua/
2: lua/app/util.lua/M#trim(). lua/app/util.lua/M#size.
3: lua/app/init.lua/ lua/app/init.lua/return#util. lua/app/util.lua/M#trim().
5: lua/app/util.lua/
6: lua/app/util.lua/M#trim()."
    );
}

#[test]
fn calls_through_a_literal_import_also_refer_to_the_returned_function() {
    let module = "-- module\nlocal function expand() end\nreturn expand\n";
    let mut files = texts(&[
        ("src/app/reader.lua", module),
        ("src/app/other.lua", module),
        (
            "src/app/runner.lua",
            "\
local read = require 'app.reader'
local expand = require('app.other')
print(read)
read()
expand()
do local function read() end read() end
",
        ),
        (
            "spec/reader_spec.lua",
            "local expand = require 'app.reader'\nit('works', function()\n  expand()\n  expand()\nend)\n",
        ),
    ]);
    let before = run(&Lua, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    assert_eq!(
        field_references(&before, "src/app/reader.lua", 2),
        [
            ("spec/reader_spec.lua", 3, 3),
            ("spec/reader_spec.lua", 4, 3),
            ("src/app/reader.lua", 3, 8),
            ("src/app/runner.lua", 4, 1),
        ]
    );
    assert_eq!(
        field_references(&before, "src/app/other.lua", 2),
        [("src/app/other.lua", 3, 8), ("src/app/runner.lua", 5, 1)]
    );
    let doc = &before.documents["src/app/runner.lua"];
    let alias = doc
        .declarations
        .iter()
        .find(|d| d.name == "read")
        .expect("alias");
    assert!(doc.symbols[alias.symbol as usize].starts_with("local "));
    let uses = doc.occurrences.iter().filter(|o| o.symbol == alias.symbol);
    let uses = uses.map(|o| (o.place.start_line + 1, o.is_definition));
    assert_eq!(
        uses.collect::<Vec<_>>(),
        [(1, true), (3, false), (4, false)]
    );

    // An alternative scalar return is absent from the evaluator's value set.
    files.insert(
        "src/app/reader.lua".into(),
        module.replace(
            "return expand",
            "if flag then return nil end\nreturn expand",
        ),
    );
    let after = run(&Lua, &files, Some(&before));
    assert_eq!(after.summary.unfinished, 0);
    assert_eq!(
        names(&after, "spec/reader_spec.lua"),
        "1: src/app/reader.lua/\n3: ?expand\n4: ?expand"
    );
    assert_eq!(after.documents, run(&Lua, &files, None).documents);
}

#[test]
fn a_rebound_import_leaves_the_call_open_under_the_exported_name() {
    for replacement in ["function() end", "nil"] {
        let main = format!(
            "local read = require 'reader'\nif flag then read = {replacement} end\nread()\n"
        );
        let run = resolve(&[
            (
                "reader.lua",
                "-- module\nlocal function expand() end\nreturn expand\n",
            ),
            ("main.lua", &main),
        ]);
        assert_eq!(names(&run, "main.lua"), "1: reader.lua/\n3: ?expand");
        assert_eq!(
            field_references(&run, "reader.lua", 2),
            [("reader.lua", 3, 8)]
        );
    }
}

#[test]
fn callable_imports_dispatch_without_naming_the_metamethod() {
    let install = "setmetatable(M, {__call = function(_, ...) return M.check_files(...) end})";
    let module = format!("local M = {{}}\nfunction M.check_files() end\n{install}\nreturn M\n");
    let main = "local run = require 'reader'\nprint(run)\nrun.check_files()\nrun({})\nrun 'x'\ndo local function run() end run() end\n";
    let mut files = texts(&[("reader.lua", &module), ("main.lua", main)]);
    let before = run(&Lua, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    let reader = &before.documents["reader.lua"];
    let method = reader
        .declarations
        .iter()
        .find(|d| d.name == "__call")
        .expect("metamethod");
    let target = &reader.symbols[method.symbol as usize];
    let dispatches = |result: &Run| {
        let doc = &result.documents["main.lua"];
        doc.occurrences
            .iter()
            .filter_map(|o| {
                let symbol = &doc.symbols[o.symbol as usize];
                symbol
                    .strip_suffix(frigg_scip::IMPLICIT_CALL_SUFFIX)
                    .map(|name| {
                        assert_eq!(name, target);
                        (o.place.start_line + 1, o.place.start_column + 1)
                    })
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(dispatches(&before), [(4, 1), (5, 1)]);
    assert!(field_references(&before, "reader.lua", 3).is_empty());
    assert_eq!(field_references(&before, "reader.lua", 2).len(), 2);

    // None of these alternatives proves a single raw __call, even if the
    // evaluator sees only one function after discarding nil or false.
    for changed in [
        format!("if flag then {install} end"),
        format!("goto skip\n{install}\n::skip::"),
        format!("{install}\nsetmetatable(M, nil)"),
        format!("{install}\nsetmetatable(M, {{__call = function() end}})"),
        format!("{install}\ngetmetatable(M).__call = nil"),
        format!("{install}\ngetmetatable(M)[key] = nil"),
        format!("{install}\nrawset(getmetatable(M), '__call', other)"),
        format!("{install}\nif flag then return nil end"),
        format!("{install}\nif flag then M = nil end"),
        install.replace("function(", "flag and function("),
        install.replace("__call", "[key]"),
        install.replace("__call", "[key] = nil, __call"),
        "setmetatable(M, make_meta())".into(),
    ] {
        files.insert("reader.lua".into(), module.replace(install, &changed));
        let after = run(&Lua, &files, Some(&before));
        assert!(dispatches(&after).is_empty(), "{changed}");
        assert_eq!(after.documents, run(&Lua, &files, None).documents);
    }
    files.insert("reader.lua".into(), module);
    for changed in [
        "if flag then run = nil end",
        "setmetatable(run, nil)",
        "getmetatable(run)[key] = nil",
    ] {
        files.insert("main.lua".into(), main.replace("print(run)", changed));
        assert!(
            dispatches(&run(&Lua, &files, Some(&before))).is_empty(),
            "{changed}"
        );
    }
}

fn implicit_calls(run: &Run) -> Vec<(&str, u32, u32, &str)> {
    let mut calls = Vec::new();
    for (path, doc) in &run.documents {
        for o in &doc.occurrences {
            let symbol = &doc.symbols[o.symbol as usize];
            if let Some(target) = symbol.strip_suffix(frigg_scip::IMPLICIT_CALL_SUFFIX) {
                let place = o.place;
                calls.push((
                    path.as_str(),
                    place.start_line + 1,
                    place.start_column + 1,
                    target,
                ));
            }
        }
    }
    calls
}

#[test]
fn a_required_callable_keeps_its_field_through_a_global_alias() {
    let task = "local T = {}\nsetmetatable(T, { __call = function() end })\nreturn T\n";
    let tools = "local M = {}\nM.run = require 'tools.task'\nreturn M\n";
    let setup = "App = {}\nApp.tools = require 'tools'\nTools = App.tools\nreturn App\n";
    let main = "\
-- Tools.run()
print(Tools.run)
Tools.run.option = true
Tools.run()
do local Tools = { run = function() end } Tools.run() end
";
    let mut files = texts(&[
        ("tools/task.lua", task),
        ("tools/init.lua", tools),
        ("setup.lua", setup),
        ("main.lua", main),
        ("tools_spec.lua", "App = require 'setup'\nTools.run()\n"),
    ]);
    let before = run(&Lua, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    let doc = &before.documents["tools/task.lua"];
    let method = doc
        .declarations
        .iter()
        .find(|d| d.name == "__call")
        .expect("metamethod");
    let target = doc.symbols[method.symbol as usize].as_str();
    assert_eq!(
        implicit_calls(&before),
        [("main.lua", 4, 7, target), ("tools_spec.lua", 2, 7, target)]
    );
    assert!(!names(&before, "main.lua").contains("?__call"));
    assert!(field_references(&before, "tools/task.lua", 2).is_empty());
    assert_eq!(
        field_references(&before, "tools/init.lua", 2),
        [
            ("main.lua", 2, 13),
            ("main.lua", 3, 7),
            ("main.lua", 4, 7),
            ("tools_spec.lua", 2, 7),
        ]
    );

    // Scalar writes and short-circuiting can leave just one inferred table.
    for (path, from, to) in [
        ("setup.lua", "Tools =", "Tools = ok and"),
        (
            "setup.lua",
            "return App",
            "if flag then Tools = nil end return App",
        ),
        (
            "setup.lua",
            "Tools = App.tools",
            "goto skip; Tools = App.tools; ::skip::",
        ),
        ("tools/init.lua", "return M", "M.run = nil return M"),
        (
            "tools/init.lua",
            "M.run",
            "setmetatable(M, { __newindex = function() end })\nM.run",
        ),
        (
            "tools/task.lua",
            "return T",
            "if flag then return nil end return T",
        ),
        (
            "main.lua",
            "print(Tools.run)",
            "setmetatable(Tools.run, nil)",
        ),
    ] {
        let changed = files[path].replace(from, to);
        let old = files.insert(path.into(), changed).expect("source");
        let after = run(&Lua, &files, Some(&before));
        assert_eq!(after.summary.unfinished, 0);
        assert!(implicit_calls(&after).is_empty(), "{to}");
        assert_eq!(
            names(&after, "main.lua").matches("?__call").count(),
            1,
            "{to}"
        );
        assert_eq!(after.documents, run(&Lua, &files, None).documents);
        files.insert(path.into(), old);
    }
}

#[test]
fn callable_factory_results_keep_their_own_references_and_dispatch_to_the_raw_method() {
    let module = "\
local M = {}
local mt = {}
function mt.__call(class, ...) return setmetatable({}, class) end
function M.make()
  local class = setmetatable({}, mt)
  class.__index = class
  return class
end
M.Stack = M.make()
local Other = M.make()
Other()
print(Other, mt.__call)
setmetatable(M, {__call = function() end})
return M
";
    let main = "\
local utils = require 'utils'
local C = utils.make()
print(C, utils.Stack)
C()
utils.Stack()
utils()
do local function C() end C() end
";
    let run = resolve(&[("utils.lua", module), ("main.lua", main)]);
    let doc = &run.documents["utils.lua"];
    let mut methods = doc
        .declarations
        .iter()
        .filter(|d| d.name == "__call")
        .map(|d| doc.symbols[d.symbol as usize].as_str());
    let class = methods.next().expect("factory metamethod");
    let module = methods.next().expect("module metamethod");
    assert_ne!(class, module);
    assert_eq!(
        implicit_calls(&run),
        [
            ("main.lua", 4, 1, class),
            ("main.lua", 5, 7, class),
            ("main.lua", 6, 1, module),
            ("utils.lua", 11, 1, class)
        ]
    );
    assert_eq!(
        field_references(&run, "utils.lua", 3),
        [("utils.lua", 12, 17)]
    );
    assert_eq!(
        field_references(&run, "utils.lua", 9),
        [("main.lua", 3, 16), ("main.lua", 5, 7)]
    );
    let main = &run.documents["main.lua"];
    let local = main
        .declarations
        .iter()
        .find(|d| d.name == "C")
        .expect("class binding");
    let uses = main.occurrences.iter().filter(|o| o.symbol == local.symbol);
    assert_eq!(
        uses.map(|o| o.place.start_line + 1).collect::<Vec<_>>(),
        [2, 3, 4]
    );
}

#[test]
fn uncertain_factories_and_overwrites_do_not_dispatch() {
    let module = "\
local M = {}
local mt = {}
function mt.__call() end
function M.make()
  local t = setmetatable({}, mt)
  return t
end
M.X = M.make()
return M
";
    let main = "local M = require 'lib'\nlocal C = M.make()\nC()\nM.X()\n";
    let mut files = texts(&[("lib.lua", module), ("main.lua", main)]);
    let before = run(&Lua, &files, None);
    let dispatches = |run: &Run| {
        implicit_calls(run)
            .into_iter()
            .map(|(_, line, ..)| line)
            .collect::<Vec<_>>()
    };
    assert_eq!(dispatches(&before), [3, 4]);
    for (old, new) in [
        (
            "function mt.__call() end",
            "if flag then function mt.__call() end end",
        ),
        (
            "function mt.__call() end",
            "mt.__call = flag and function() end",
        ),
        (
            "function mt.__call() end",
            "setmetatable(mt, {__index = {__call = function() end}})",
        ),
        ("return t", "if flag then return end return t"),
        ("return t", "if flag then return nil end return t"),
        ("return t", "return flag and t"),
        ("return t", "if flag then t = nil end return t"),
        ("return t", "setmetatable(t, {}) return t"),
        ("{}, mt", "{}, flag and mt"),
        ("return M", "if flag then return nil end return M"),
        ("return M", "if flag then M.make = nil end return M"),
        ("return M", "mt.__call = nil return M"),
        ("return M", "mt[key] = nil return M"),
        ("return M", "rawset(mt, '__call', nil) return M"),
        ("return M", "if flag then mt = nil end return M"),
    ] {
        files.insert("lib.lua".into(), module.replace(old, new));
        let after = run(&Lua, &files, Some(&before));
        assert_eq!(after.summary.unfinished, 0);
        assert!(dispatches(&after).is_empty(), "{new}");
        assert_eq!(after.documents, run(&Lua, &files, None).documents);
    }
    files.insert("lib.lua".into(), module.into());
    for (changed, expected) in [
        ("if flag then C = nil end", vec![4]),
        ("setmetatable(C, nil)", vec![4]),
        ("debug.setmetatable(C, nil)", vec![4]),
        ("M.X = nil", vec![3]),
        ("setmetatable(M.X, {})", vec![3]),
        ("if flag then M = nil end", vec![]),
        ("getmetatable(C)[key] = nil", vec![]),
        ("debug.getmetatable(C).__call = nil", vec![]),
        ("getmetatable(M.X).__call = other", vec![]),
    ] {
        files.insert(
            "main.lua".into(),
            main.replace("C()", &format!("{changed}; C()")),
        );
        let after = run(&Lua, &files, Some(&before));
        assert_eq!(after.summary.unfinished, 0);
        assert_eq!(dispatches(&after), expected, "{changed}");
    }
}

#[test]
fn classes_find_the_methods_of_their_parents() {
    let run = resolve(&[
        (
            "base.lua",
            "\
local Base = { size = 1 }
Base.__index = Base
function Base:extend(more)
  more = more or {}
  setmetatable(more, self)
  self.__index = self
  return more
end
function Base.new(name)
  local self = setmetatable({}, Base)
  self.name = name
  return self
end
function Base:run() return self.name end
function Base:stop() end
return Base
",
        ),
        (
            "child.lua",
            "\
local Base = require('base')
local Child = Base:extend{ limit = 3 }
function Child:run()
  self:stop()
  Base.run(self)
  return self.limit + self.size
end
local one = Base.new('one')
one:run()
one.name = 'two'
Child:run()
return Child
",
        ),
    ]);
    assert_eq!(
        names(&run, "child.lua"),
        "\
1: base.lua/
2: base.lua/Base#extend(). =child.lua/Child#limit.
3: =child.lua/Child#run().
4: base.lua/Base#stop().
5: base.lua/Base#run().
6: child.lua/Child#limit. base.lua/Base#size.
8: base.lua/Base#new().
9: base.lua/Base#run().
10: base.lua/Base#name.
11: child.lua/Child#run()."
    );
}

#[test]
fn a_computed_key_on_another_base_does_not_define_a_method() {
    let host = "\
---@class GCHost
local Host = Class 'GCHost'
function Host:bindGC(obj) end
";
    let document = "\
---@class Document: Class.Base, GCHost
local M = Class 'Document'
Extends('Document', 'GCHost')
function M:__init(other)
  other:bindGC()
  self:bindGC(unsubscribe)
  self:bindGC(function () end)
end
";
    let base = "\
---@class Class.Base
local Base = {}
---@param obj Class.Base
local function preset(obj, key, value) obj[key] = value end
";
    let files = |base, main| [("gc.lua", host), ("base.lua", base), ("main.lua", main)];
    let run = resolve(&files(base, document));
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: =@class/Document# @class/Class.Base# @class/GCHost#
4: =@class/Document#__init().
5: ?bindGC
6: @class/GCHost#bindGC().
7: @class/GCHost#bindGC()."
    );
    assert_eq!(
        last(&files("", document), "bindGC"),
        "@class/GCHost#bindGC()."
    );
    let open = "frigg open lua . bindGC.";
    let competing = format!("{base}function Base:bindGC() end\n");
    assert_eq!(last(&files(&competing, document), "bindGC"), open);
    let shadowed = format!("{document}M[key] = function () end\n");
    assert_eq!(last(&files(base, &shadowed), "bindGC"), open);
}

#[test]
fn a_computed_registration_marks_only_the_stored_local_function() {
    let base = "\
local Base = {}
function Base:attach(key, value, other) self.handlers[key] = value end
return Base
";
    let plugin = "\
local Plugin = class(require 'base')
local function handle() end
local function other() end
function Plugin:init()
  self:attach('run', handle, other)
  self.handlers:run()
  do local function handle() end handle() end
end
";
    let mut files = texts(&[("base.lua", base), ("plugin.lua", plugin)]);
    let before = run(&Lua, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    let doc = &before.documents["plugin.lua"];
    let handle = doc
        .declarations
        .iter()
        .find(|d| d.name == "handle")
        .expect("registered function");
    let symbol = &doc.symbols[handle.symbol as usize];
    assert!(symbol.starts_with("local "));
    assert_eq!(
        field_references(&before, "plugin.lua", 2),
        [("plugin.lua", 5, 22)]
    );
    let marker = frigg_scip::escape_symbol("lua", &format!("local plugin.lua:{symbol}"));
    let markers = |run: &Run| {
        let doc = &run.documents["plugin.lua"];
        doc.occurrences
            .iter()
            .filter(|o| !o.is_definition && o.place.start_column == o.place.end_column)
            .map(|o| {
                assert_eq!(doc.symbols[o.symbol as usize], marker);
                (o.place.start_line + 1, o.place.start_column + 1)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(markers(&before), [(5, 22)]);
    assert!(implicit_calls(&before).is_empty());

    for store in [
        "self.handlers[key] = handle",
        "self.attach(self, 'run', handle, other)",
    ] {
        let changed = plugin.replace("self:attach('run', handle, other)", store);
        let direct = resolve(&[("base.lua", base), ("plugin.lua", &changed)]);
        assert_eq!(markers(&direct).len(), 1, "{store}");
    }

    // The same call is not registration if the callee never stores that input.
    for body in [
        "print(key, value)",
        "self.handlers[value] = true",
        "value = nil; self.handlers[key] = value",
    ] {
        files.insert(
            "base.lua".into(),
            base.replace("self.handlers[key] = value", body),
        );
        let after = run(&Lua, &files, Some(&before));
        assert!(markers(&after).is_empty());
        assert_eq!(after.documents, run(&Lua, &files, None).documents);
    }
}

#[test]
fn installing_a_local_under_another_field_marks_the_read_not_a_call() {
    let path = "plugin.lua";
    let source = "\
local M = {}
local leading = function() end
local function direct() end
install(function()
  host.typesetter.leadingFor = leading
end)
host.typesetter:leadingFor()
M.direct = direct
direct()
send({ hook = direct })
return M
";
    let run = resolve(&[(path, source)]);
    let doc = &run.documents[path];
    let leading = doc
        .declarations
        .iter()
        .find(|d| d.name == "leading")
        .expect("installed function");
    let symbol = &doc.symbols[leading.symbol as usize];
    let marker = frigg_scip::escape_symbol("lua", &format!("local {path}:{symbol}"));
    let markers = doc
        .occurrences
        .iter()
        .filter(|o| !o.is_definition && o.place.start_column == o.place.end_column)
        .map(|o| {
            assert_eq!(doc.symbols[o.symbol as usize], marker);
            (o.place.start_line + 1, o.place.start_column + 1)
        });
    assert_eq!(markers.collect::<Vec<_>>(), [(5, 32)]);
    assert_eq!(field_references(&run, path, 2), [(path, 5, 32)]);
    assert_eq!(
        field_references(&run, path, 3),
        [(path, 8, 3), (path, 8, 12), (path, 9, 1), (path, 10, 15)]
    );
    assert!(implicit_calls(&run).is_empty());
}

#[test]
fn annotations_say_what_a_value_is() {
    let run = resolve(&[
        (
            "types.lua",
            "\
---@class Shape
---@field name string
---@field on_click? fun(self: Shape)
local Shape = {}
function Shape:draw() end
---@class Circle: Shape
---@field center Point
---@alias Point { x: number, y: number }
",
        ),
        (
            "use.lua",
            "\
---@param circle Circle
---@return Shape[]
local function show(circle)
  circle:draw()
  circle.on_click = function() end
  return circle.center.x
end
for _, shape in ipairs(show()) do
  shape.name = 1
end
",
        ),
    ]);
    assert_eq!(
        names(&run, "use.lua"),
        "\
1: @class/Circle#
2: @class/Shape#
4: @class/Shape#draw().
5: @class/Shape#on_click().
6: @class/Circle#center. types.lua/@type#x.
9: @class/Shape#name."
    );
    let class = "7:1-7";
    assert!(!run.documents["types.lua"].to_string().contains(class));
    let types = run.documents["types.lua"].to_string();
    assert!(
        types.contains("Circle# Class implements frigg lua . . `@class`/Shape#"),
        "{types}"
    );
}

#[test]
fn a_typed_class_field_owns_its_conditional_initialization() {
    let document = "\
---@class Document
local M = Class 'Document'
---@type Diagnostic.File?
M.diagnostic = nil
";
    let diagnostic = "\
---@class Diagnostic.File
local M = Class 'Diagnostic.File'
function M:refreshAfter(delay) end
---@class Diagnostic.Scope
local Scope = {}
function Scope:refreshAfter(delay) end
---@return Diagnostic.Scope
function other() end
";
    let main = "\
---@param document Document
local function changed(document)
  local diagnostic = document.diagnostic
  if not diagnostic then
    diagnostic = New 'Diagnostic.File' (document)
    document.diagnostic = diagnostic
  end
  diagnostic:refreshAfter(1)
end
";
    // The writer sorts before the declaration.
    let files = |main| {
        [
            ("main.lua", main),
            ("scope/document.lua", document),
            ("file.lua", diagnostic),
        ]
    };
    let run = resolve(&files(main));
    assert_eq!(
        names(&run, "scope/document.lua"),
        "\
1: =@class/Document#
3: @class/Diagnostic.File#
4: =@class/Document#diagnostic."
    );
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: @class/Document#
3: @class/Document#diagnostic.
6: @class/Document#diagnostic.
8: @class/Diagnostic.File#refreshAfter()."
    );
    let path = "main.lua";
    assert_eq!(
        field_references(&run, path, 3),
        [(path, 4, 10), (path, 5, 5), (path, 6, 27), (path, 8, 3)]
    );
    // Neither a matching constructor string nor the first read suffices.
    for changed in &[
        main.replace("if not diagnostic", "if enabled"),
        main.replace("document.diagnostic =", "another.diagnostic ="),
        main.replace("document.diagnostic =", "document.other ="),
        main.replace(" = diagnostic\n", " = enabled and diagnostic\n"),
        main.replace("New 'Diagnostic.File' (document)", "other()"),
        main.replace("  diagnostic:", "  diagnostic = other()\n  diagnostic:"),
    ] {
        assert_eq!(
            last(&files(changed), "refreshAfter"),
            "frigg open lua . refreshAfter.",
            "{changed}"
        );
    }
}

#[test]
fn a_forward_signature_types_the_captured_receiver() {
    let scope = "\
---@class Scope
local M = Class 'Scope'
---@return Document?
function M:getDocument(uri) end
";
    let document = "\
---@class Document
local M = Class 'Document'
---@type Feature.Diagnostic.File?
M.diagnostic = nil
---@class Feature.Diagnostic.File
local File = Class 'Feature.Diagnostic.File'
function File:isCurrent(document) end
";
    let main = "\
---@class Feature.Diagnostic.Scope
---@field scope Scope
local M = Class 'Feature.Diagnostic.Scope'

---@type fun(self: Feature.Diagnostic.Scope, resume: boolean): Task
local refreshWorkspace

refreshWorkspace = function (self, resume)
  local scope = self.scope
  executeSync(function (task)
    local document = scope:getDocument(uri)
    if document then
      local diagnostic = document.diagnostic
      if not diagnostic then
        diagnostic = New 'Feature.Diagnostic.File' (scope, uri)
        document.diagnostic = diagnostic
      end
      diagnostic:isCurrent(document)
    end
  end)
end
";
    let files = |main| {
        [
            ("main.lua", main),
            ("scope/document.lua", document),
            ("scope/scope.lua", scope),
        ]
    };
    let run = resolve(&files(main));
    assert!(names(&run, "scope/document.lua").contains("4: =@class/Document#diagnostic."));
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: =@class/Feature.Diagnostic.Scope#
2: =@class/Feature.Diagnostic.Scope#scope. @class/Scope#
5: @class/Feature.Diagnostic.Scope#
9: @class/Feature.Diagnostic.Scope#scope.
11: @class/Scope#getDocument().
13: @class/Document#diagnostic.
16: @class/Document#diagnostic.
18: @class/Feature.Diagnostic.File#isCurrent()."
    );
    let path = "main.lua";
    assert_eq!(
        field_references(&run, path, 13),
        [(path, 14, 14), (path, 15, 9), (path, 16, 31), (path, 18, 7)]
    );
    let renamed = main.replace("fun(self:", "fun(owner:");
    assert_eq!(
        last(&files(&renamed), "getDocument"),
        "@class/Scope#getDocument()."
    );
    for changed in &[
        main.replace(
            "local refreshWorkspace",
            "local refreshWorkspace\nlocal refreshWorkspace",
        ),
        main.replace(
            "refreshWorkspace =",
            "---@param self any\nrefreshWorkspace =",
        ),
        format!("{main}refreshWorkspace = function () end\n"),
    ] {
        assert_eq!(
            last(&files(changed), "getDocument"),
            "frigg open lua . getDocument.",
            "{changed}"
        );
    }
}

#[test]
fn assigning_a_same_named_local_keeps_the_field_and_its_value_distinct() {
    let text = "\
local function new_value() return {} end
local function fill(flag)
  local secondaries
  if flag then secondaries = {} end
  local value = new_value()
  if secondaries then
    value.secondaries = secondaries
    table.insert(secondaries, value)
    secondaries.used = true
    print(value.secondaries.used)
  end
end
";
    let path = "main.lua";
    let run = resolve(&[(path, text)]);
    assert_eq!(
        field_references(&run, path, 3),
        [
            (path, 4, 16),
            (path, 6, 6),
            (path, 7, 25),
            (path, 8, 18),
            (path, 9, 5),
        ]
    );
    assert_eq!(
        field_references(&run, path, 5),
        [(path, 7, 5), (path, 8, 31), (path, 10, 11)]
    );
    assert_eq!(field_references(&run, path, 7), [(path, 10, 17)]);
    assert_eq!(field_references(&run, path, 9), [(path, 10, 29)]);
}

#[test]
fn data_writes_preserve_module_exports_methods_and_field_aliases() {
    let source = "\
local M = {}
local defaults = {}
local function run() end
local item = {}
item.defaults = defaults
M.defaults = defaults
M.run = run
item.run = run
return M
";
    let main = "\
local source = require 'source'
local copy = {}
copy.defaults = source.defaults
source.run(copy.defaults)
";
    let run = resolve(&[("source.lua", source), ("main.lua", main)]);
    assert_eq!(
        field_references(&run, "source.lua", 2),
        [
            ("main.lua", 3, 6),
            ("main.lua", 3, 24),
            ("main.lua", 4, 17),
            ("source.lua", 5, 17),
            ("source.lua", 6, 3),
            ("source.lua", 6, 14),
        ]
    );
    assert_eq!(
        field_references(&run, "source.lua", 3),
        [
            ("main.lua", 4, 8),
            ("source.lua", 7, 3),
            ("source.lua", 7, 9),
            ("source.lua", 8, 6),
            ("source.lua", 8, 12),
        ]
    );
}

#[test]
fn an_inline_argument_key_is_not_a_reexport_of_its_local_value() {
    let text = "\
local function warn(chstate, node)
   local indexing
   if node then
      indexing = {}
      indexing[1] = true
      indexing[2] = false
      indexing[3] = node[1]
   end
   chstate:warn_range('111', node, {
      indexing = indexing,
   })
end
local defaults = {}
return setmetatable({ defaults = defaults }, {})
";
    let path = "warnings.lua";
    let run = resolve(&[
        (path, text),
        ("main.lua", "print(require('warnings').defaults)"),
    ]);
    assert_eq!(
        field_references(&run, path, 2),
        [
            (path, 4, 7),
            (path, 5, 7),
            (path, 6, 7),
            (path, 7, 7),
            (path, 10, 18),
        ]
    );
    assert!(field_references(&run, path, 10).is_empty());
    // A call argument that is itself the module export still exposes the local.
    assert_eq!(
        field_references(&run, path, 13),
        [("main.lua", 1, 27), (path, 14, 23), (path, 14, 34)]
    );
}

#[test]
fn a_typed_table_key_is_not_a_reexport_of_its_value() {
    let run = resolve(&[
        (
            "document.lua",
            "\
---@class Converter
---@class Document
local M = {}
---@type Converter
M.converter = nil
",
        ),
        (
            "main.lua",
            "\
---@class Diagnostic.Param
---@field converter Converter

---@param document Document
local function diagnose(document)
  local converter = document.converter
  ---@type Diagnostic.Param
  local param = { converter = converter }
  print(param.converter)
  ---@type Diagnostic.Param|Document
  local either = { converter = converter }
  ---@type Diagnostic.Param
  local wrapped = adapt({ converter = document.converter })
  return { converter = converter }
end
",
        ),
    ]);
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: =@class/Diagnostic.Param#
2: =@class/Diagnostic.Param#converter. @class/Converter#
4: @class/Document#
6: @class/Document#converter.
7: @class/Diagnostic.Param#
8: @class/Diagnostic.Param#converter.
9: @class/Diagnostic.Param#converter.
10: @class/Diagnostic.Param# @class/Document#
11: =main.lua/diagnose().either#converter.
12: @class/Diagnostic.Param#
13: @class/Document#converter. @class/Document#converter.
14: @class/Document#converter."
    );
    let path = "main.lua";
    assert_eq!(
        field_references(&run, path, 6),
        [(path, 8, 31), (path, 11, 32), (path, 14, 24)]
    );
}

#[test]
fn argument_keys_refer_to_the_parameter_fields_not_the_result() {
    let parser = "\
---@class LuaParser.Ast
---@field version string

---@class (shape) LuaParser.CompileOptions
---@field version? string
---@field jit? boolean

---@param text string
---@param options? LuaParser.CompileOptions
---@return LuaParser.Ast
local function parse(text, options)
  if options?.jit then print(text) end
  return { version = '5.1' }
end
return { parse = parse }
";
    let main = "\
local parser = require 'parser'
local function run(text)
    local ast = parser.parse(text, {
        version = '5.1',
        jit = true,
    })
    print(ast.version, ast.jit)
end
";
    let run = resolve(&[("parser/init.lua", parser), ("main.lua", main)]);
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: parser/init.lua/
3: parser/init.lua/return#parse().
4: @class/LuaParser.CompileOptions#version.
5: @class/LuaParser.CompileOptions#jit.
7: @class/LuaParser.Ast#version. ?jit"
    );
    // Starting at the field declaration must find both the read and the argument key.
    assert_eq!(
        field_references(&run, "parser/init.lua", 6),
        [("main.lua", 5, 9), ("parser/init.lua", 12, 15)]
    );
}

fn field_references<'a>(run: &'a Run, path: &str, line: u32) -> Vec<(&'a str, u32, u32)> {
    let document = &run.documents[path];
    let field = document
        .occurrences
        .iter()
        .find(|o| o.is_definition && o.place.start_line + 1 == line)
        .expect("field definition");
    let symbol = &document.symbols[field.symbol as usize];
    let mut references = Vec::new();
    for (source, document) in &run.documents {
        if source != path && symbol.starts_with("local ") {
            continue;
        }
        for o in &document.occurrences {
            if !o.is_definition && &document.symbols[o.symbol as usize] == symbol {
                references.push((
                    source.as_str(),
                    o.place.start_line + 1,
                    o.place.start_column + 1,
                ));
            }
        }
    }
    references
}

#[test]
fn string_index_calls_use_the_declared_input_unless_a_named_field_wins() {
    let args = "\
---@class SpawnArgs
---@field with_paths string[]?
---@class OtherArgs
---@field with_paths string[]
---@class Result
---@field title string

---@param opts SpawnArgs
local function spawn(opts)
  if opts.with_paths then print(opts.with_paths) end
end
";
    let commands = "\
---@class Commands
---@field strict_mode boolean
---@field [string] async fun(opts: SpawnArgs): Result
---@field specific fun(opts: OtherArgs): Result
local Commands = {}
function Commands.existing(opts) end
";
    let main = "\
---@class Context
---@field spawn Commands
local Context = {}
function Context:run()
  pcall(function()
    self.spawn.python { '-c', with_paths = {}, title = 'local' }
    if self.spawn.strict_mode then return end
  end)
  self.spawn['lua']({ with_paths = {} })
  self.spawn.specific { with_paths = {} }
  self.spawn.strict_mode { with_paths = {} }
  self.spawn.existing { with_paths = {} }
  self.spawn:python { with_paths = {} }
  self.spawn.python(nil, { with_paths = {} })
  vim.notify('hello', nil, { title = 'other', with_paths = {} })
  self.spawn[1] { with_paths = {} }
  self.spawn[key] { with_paths = {} }
end
";
    let run = resolve(&[
        ("args.lua", args),
        ("commands.lua", commands),
        ("main.lua", main),
    ]);
    let links = names(&run, "main.lua");
    assert!(
        links.contains("6: @class/Context#spawn. @class/SpawnArgs#with_paths."),
        "{links}"
    );
    assert_eq!(
        field_references(&run, "args.lua", 2),
        [
            ("args.lua", 10, 11),
            ("args.lua", 10, 38),
            ("main.lua", 6, 31),
            ("main.lua", 9, 23),
        ]
    );
    assert_eq!(
        field_references(&run, "args.lua", 4),
        [("main.lua", 10, 25)]
    );
    assert_eq!(
        field_references(&run, "commands.lua", 2),
        [("main.lua", 7, 19), ("main.lua", 11, 14)]
    );
    assert!(field_references(&run, "args.lua", 6).is_empty());
    let own = |name| {
        run.documents["main.lua"]
            .declarations
            .iter()
            .filter(|d| d.name == name)
            .count()
    };
    assert_eq!(own("title"), 2);
    assert_eq!(own("with_paths"), 7);
}

#[test]
fn a_computed_string_call_uses_the_map_input_and_keeps_callback_writes_as_references() {
    let spawn = "\
---@alias Commands table<string, async fun(opts: Args): Result>
---@type Commands
local commands = {}
---@class Args
---@field on_spawn fun(pid: integer)
---@field limits Limits
---@class Limits
---@field timeout number
---@class Result
---@field on_spawn boolean
---@param args Args
local function notify(args) args.on_spawn(1) end
return commands
";
    let main = "\
local spawn = require 'spawn'
---@param opts { cmd: string }
local function check(opts)
    spawn[opts.cmd] {
        on_spawn = function(pid) end,
        limits = { timeout = 1 },
    }
end
";
    let wrapper = "\
---@param args Args
local function wrap(args)
    local on_spawn = args.on_spawn
    args.on_spawn = function(pid) on_spawn(pid) end
end
";
    // The writer sorts before the declaration. Its captured local is a different symbol.
    let run = resolve(&[("a.lua", wrapper), ("main.lua", main), ("spawn.lua", spawn)]);
    assert_eq!(
        field_references(&run, "spawn.lua", 5),
        [
            ("a.lua", 3, 27),
            ("a.lua", 4, 10),
            ("main.lua", 5, 9),
            ("spawn.lua", 12, 34),
        ]
    );
    assert_eq!(
        field_references(&run, "spawn.lua", 8),
        [("main.lua", 6, 20)]
    );
    assert!(field_references(&run, "spawn.lua", 10).is_empty());
    let doc = &run.documents["a.lua"];
    let local = doc
        .declarations
        .iter()
        .find(|d| d.name == "on_spawn")
        .expect("local callback");
    assert!(doc.symbols[local.symbol as usize].starts_with("local "));
    assert_eq!(
        doc.occurrences
            .iter()
            .filter(|o| o.symbol == local.symbol)
            .count(),
        2
    );
}

#[test]
fn a_computed_call_needs_one_declared_string_map_and_a_string_key() {
    let main = "\
---@class Args
---@field flag boolean
---@class Other
---@field flag boolean
---@param key string
---@param mixed string | integer
local function run(key, mixed)
    local commands = require 'commands'
    commands[key] { flag = true }
    commands[1] { flag = true }
    commands[unknown] { flag = true }
    commands[mixed] { flag = true }
    commands[key](nil, { flag = true })
    local untyped = {}
    untyped[key] { flag = true }
end
---@alias MaybeArgs Args | integer
";
    let map = "table<string, fun(opts: Args)>";
    for (ty, write, expected) in [
        (map, "", Some(("main.lua", 9, 21))),
        (
            "table<string, fun(first, opts: Args)>",
            "",
            Some(("main.lua", 13, 26)),
        ),
        (map, "commands[unknown] = function() end", None),
        (map, "commands.special = function() end", None),
        ("table", "", None),
        ("table<integer, fun(opts: Args)>", "", None),
        ("table<'only', fun(opts: Args)>", "", None),
        ("table<string, fun(opts: Args | unknown)>", "", None),
        ("table<string, fun(opts: Args | Other)>", "", None),
        ("table<string, fun(opts: MaybeArgs)>", "", None),
        ("table<string, fun(opts: Args)> | unknown", "", None),
        (
            "table<string, fun(opts: Args)> | table<string, fun(opts: Other)>",
            "",
            None,
        ),
    ] {
        let commands = format!("---@type {ty}\nlocal commands = {{}}\n{write}\nreturn commands");
        let run = resolve(&[("commands.lua", &commands), ("main.lua", main)]);
        let refs = field_references(&run, "main.lua", 2);
        assert_eq!(refs, expected.as_slice(), "{ty} {write}");
        assert!(
            field_references(&run, "main.lua", 4).is_empty(),
            "{ty} {write}"
        );
        let own = run.documents["main.lua"]
            .declarations
            .iter()
            .filter(|d| d.name == "flag")
            .count();
        assert_eq!(own, 8 - refs.len(), "{ty} {write}");
    }
}

#[test]
fn declared_methods_still_define_their_annotated_slots() {
    let main = "\
---@class Service
---@field run fun(self: Service)
local Service = {}
function Service:run() end
Service:run()
";
    let run = resolve(&[("main.lua", main)]);
    assert_eq!(
        field_references(&run, "main.lua", 4),
        [("main.lua", 2, 11), ("main.lua", 5, 9)]
    );
}

#[test]
fn an_index_signature_must_be_unambiguous_and_accept_string_keys() {
    let main = "\
---@class Args
---@field flag boolean
---@class Other
---@field flag boolean
---@type Commands
local commands
commands.run { flag = true }
";
    for fields in [
        "---@field [integer] fun(opts: Args)",
        "---@field ['other'] fun(opts: Args)",
        "---@field [string] fun(opts: Args|Other)",
        "---@field [string] fun(opts: Args|unknown)",
        "---@field [string] fun(opts: Args)\n---@class Args",
        "---@field [string] fun(opts: Args)\nlocal Commands = {}\nCommands[key] = function() end",
        "---@field [string] fun(opts: Args)\n---@field [string] fun(opts: Other)",
        "---@field [string] fun(opts: Args)\n---@field [string] boolean",
        "---@field [string] fun(opts: Args)\n---@field run boolean",
        "---@field [string] fun(opts: Args)\n---@field run fun(opts: Other)\n---@field run boolean",
    ] {
        let commands = format!("---@class Commands\n{fields}\n");
        let run = resolve(&[("commands.lua", &commands), ("main.lua", main)]);
        let doc = &run.documents["main.lua"];
        assert_eq!(
            doc.declarations.iter().filter(|d| d.name == "flag").count(),
            3,
            "{fields}: {doc}"
        );
    }
}

#[test]
fn nested_literal_keys_follow_only_declared_field_types() {
    let types = "\
---@class Source
---@field version_overrides? string[]
---@class Spec
---@field source Source
---@class Other
---@field version_overrides string[]
";
    let compiler = "\
local M = {}
---@param spec Spec
function M.parse(spec)
    local source = spec.source
    print(source.version_overrides)
    return dissoc('version_overrides', source)
end
return M
";
    let spec = "\
local compiler = require 'compiler'
compiler.parse { source = { version_overrides = {} } }
compiler.parse { ['source'] = ({ version_overrides = {} }) }
compiler.parse { unrelated = { version_overrides = {} } }
compiler.parse { [key] = { version_overrides = {} } }
compiler.parse { source = wrap { version_overrides = {} } }
check { source = { version_overrides = {} } }
compiler.parse {
    ---@type Other
    source = { version_overrides = {} },
}
";
    let path = "tests/release_spec.lua";
    let files = |types: &str| {
        texts(&[
            ("types.lua", types),
            ("compiler.lua", compiler),
            (path, spec),
        ])
    };
    let before = run(&Lua, &files(types), None);
    assert_eq!(before.summary.unfinished, 0);
    assert_eq!(
        field_references(&before, "types.lua", 2),
        [("compiler.lua", 5, 18), (path, 2, 29), (path, 3, 34)]
    );
    assert_eq!(field_references(&before, "types.lua", 6), [(path, 10, 16)]);
    // Changing only the declaration must detach both unchanged nested keys.
    for ty in ["Source | Other", "Source | unknown", "unknown"] {
        let edited = files(&types.replace("source Source", &format!("source {ty}")));
        let after = run(&Lua, &edited, Some(&before));
        assert_eq!(after.summary.unfinished, 0);
        assert!(field_references(&after, "types.lua", 2).is_empty(), "{ty}");
        assert_eq!(field_references(&after, "types.lua", 6), [(path, 10, 16)]);
        assert_eq!(after.documents, run(&Lua, &edited, None).documents);
    }
}

#[test]
fn nested_keys_in_a_class_fallback_refer_to_the_declared_shape() {
    let shape = "{ line_map: table<number, string>, id_map: table<string, number> }";
    let main = "\
---@param given Output?
local function render(given)
    ---@class Output
    ---@field cursors SHAPE
    local output = given or {
        cursors = { line_map = {}, id_map = {} },
    }
    return output.cursors.line_map, output.cursors.id_map
end
";
    let main = main.replace("SHAPE", shape);
    let spec = "check { cursors = { line_map = {}, id_map = {} } }";
    let run = resolve(&[("main.lua", &main), ("tests/ui_spec.lua", spec)]);
    let doc = &run.documents["main.lua"];
    let other = &run.documents["tests/ui_spec.lua"];
    for name in ["line_map", "id_map"] {
        let field = doc
            .declarations
            .iter()
            .find(|d| d.name == name)
            .expect("shape field");
        let uses = doc
            .occurrences
            .iter()
            .filter(|o| o.symbol == field.symbol)
            .map(|o| (o.place.start_line + 1, o.is_definition))
            .collect::<Vec<_>>();
        assert_eq!(uses, [(4, true), (6, false), (8, false)], "{name}");
        assert!(other.declarations.iter().any(|d| d.name == name));
        assert!(!other.symbols.contains(&doc.symbols[field.symbol as usize]));
    }
    for suffix in [
        " | unknown",
        " | { line_map: string }",
        "\n    ---@field cursors unknown",
    ] {
        let edited = main.replace(shape, &format!("{shape}{suffix}"));
        let run = resolve(&[("main.lua", &edited)]);
        let keys = &run.documents["main.lua"].declarations;
        assert_eq!(
            keys.iter().filter(|d| d.name == "id_map").count(),
            2,
            "{suffix}"
        );
    }
}

#[test]
fn nested_keys_require_a_unique_annotation_at_each_step() {
    let main = "\
---@class Leaf
---@field flag boolean
---@type Leaf
local value = {}
---@class Root
---@field child { nested: Leaf }
---@field duplicate Leaf
---@field duplicate Leaf
local defaults = {
    inferred = value,
    ---@type Leaf
    typed = {},
}
---@class Other
---@field duplicate Leaf
---@param opts Root | Other
local function setup(opts) end
setup { child = { nested = { flag = true } } }
setup { duplicate = { flag = true } }
---@type Root
local opts = {
    child = { nested = { flag = true } },
    duplicate = { flag = true },
    inferred = { flag = true },
    typed = { flag = true },
}
---@param rows Root[]
local function many(rows) end
many { { child = { nested = { flag = true } } } }
";
    let run = resolve(&[("main.lua", main)]);
    assert_eq!(
        field_references(&run, "main.lua", 2),
        [
            ("main.lua", 18, 30),
            ("main.lua", 22, 26),
            ("main.lua", 29, 31),
        ]
    );
}

#[test]
fn nested_record_or_list_keys_follow_the_input_field_not_the_result() {
    let common = "\
---@class BuildInstruction
---@field env? table<string, string>
---@class SpawnArgs
---@field env? table<string, string>
---@param opts SpawnArgs
local function spawn(opts) end
---@param build BuildInstruction
local function run(build)
    spawn { env = build.env }
end
";
    let generic = "\
---@class DownloadSource
---@class BuildSource
---@field build BuildInstruction | BuildInstruction[]
---@param source DownloadSource | BuildSource
local function parse(source) end
---@param build BuildInstruction
local function normalize(build)
    build.env = {}
end
return { parse = parse }
";
    let spec = "\
local generic = require 'generic'
assert.same(Result.success { build = { env = {} } }, generic.parse {
    build = { env = {} },
})
generic.parse { build = {
    { env = {} },
    { env = {} },
} }
generic.parse { build = { wrap { env = {} } } }
generic.parse { build = { [key] = { env = {} } } }
";
    let path = "tests/build_spec.lua";
    let files = |generic: &str| {
        texts(&[
            ("common.lua", common),
            ("generic.lua", generic),
            (path, spec),
        ])
    };
    let before = run(&Lua, &files(generic), None);
    assert_eq!(before.summary.unfinished, 0);
    let read = ("common.lua", 9, 25);
    let write = ("generic.lua", 8, 11);
    let all = [read, write, (path, 3, 15), (path, 6, 7), (path, 7, 7)];
    assert_eq!(field_references(&before, "common.lua", 2), all);
    assert_eq!(
        field_references(&before, "common.lua", 4),
        [("common.lua", 9, 13)]
    );
    // Re-evaluate the same caller when only the nested field annotation changes.
    let no_inputs = &[read, write][..];
    for (ty, expected) in [
        ("BuildInstruction[] | BuildInstruction", &all[..]),
        (
            "BuildInstruction[]",
            &[read, write, (path, 6, 7), (path, 7, 7)],
        ),
        ("BuildInstruction", &[read, write, (path, 3, 15)]),
        ("BuildInstruction | SpawnArgs[]", no_inputs),
        ("BuildInstruction | BuildInstruction[] | unknown", no_inputs),
        (
            "BuildInstruction | table<string, BuildInstruction>",
            no_inputs,
        ),
        ("(BuildInstruction | SpawnArgs)[]", no_inputs),
    ] {
        let edited = files(&generic.replace("BuildInstruction | BuildInstruction[]", ty));
        let after = run(&Lua, &edited, Some(&before));
        assert_eq!(after.summary.unfinished, 0);
        assert_eq!(field_references(&after, "common.lua", 2), expected, "{ty}");
        assert_eq!(
            field_references(&after, "common.lua", 4),
            [("common.lua", 9, 13)],
            "{ty}"
        );
        assert_eq!(after.documents, run(&Lua, &edited, None).documents);
    }
}

#[test]
fn union_argument_keys_need_one_declared_field_and_no_unknown_arms() {
    let sources = "\
---@class Source
---@class Asset
---@class Release : Source
---@field asset Asset | Asset[]
---@field shared string
---@class Build : Source
---@field build string
---@field shared string

---@class ParsedRelease
local parsed = {
    asset = {}
}
---@class ParsedBuild
local built = { build = true }
";
    let github = "\
local M = {}
---@param source Release | Build
function M.parse(source)
    if source.asset then return true end
end
---@param source ParsedRelease | ParsedBuild
function M.install(source)
    if source.asset then return true end
end
---@param source Release | Build | unknown
function M.open(source) end
---@param source Release | Missing
function M.external(source) end
---@param source Release | ParsedRelease
function M.mixed(source) end
return M
";
    let spec = "\
local github = require 'github'
check(success { asset = {} }, github.parse({
    asset = {},
    shared = 'one',
}))
check(success { asset = {} }, github.parse({
    asset = { {} },
}))
github.parse { build = 'local' }
github.open { asset = {} }
github.external { asset = {} }
github.mixed { asset = {} }
github.install { asset = {} }
";
    let run = resolve(&[
        ("sources.lua", sources),
        ("github/init.lua", github),
        ("tests/release_spec.lua", spec),
    ]);
    assert_eq!(
        field_references(&run, "sources.lua", 4),
        [
            ("github/init.lua", 4, 15),
            ("tests/release_spec.lua", 3, 5),
            ("tests/release_spec.lua", 7, 5),
        ]
    );
    assert_eq!(
        field_references(&run, "sources.lua", 7),
        [("tests/release_spec.lua", 9, 16)]
    );
    assert_eq!(
        field_references(&run, "sources.lua", 12),
        [("github/init.lua", 8, 15)]
    );
    // The expected outputs, ambiguous key and last four calls keep their own keys.
    let keys = &run.documents["tests/release_spec.lua"].declarations;
    assert_eq!(keys.iter().filter(|d| d.name == "asset").count(), 6);
    assert_eq!(keys.iter().filter(|d| d.name == "shared").count(), 1);
}

#[test]
fn list_argument_keys_refer_to_the_element_fields_across_files() {
    let common = "\
local M = {}
---@class DownloadItem
---@field download_url string
---@field out_file string

---@param ctx table
---@param downloads DownloadItem[]
function M.download_files(ctx, downloads)
    for _, item in ipairs(downloads) do
        print(item.out_file, item.download_url)
    end
end
return M
";
    let spec = "\
local common = require 'common'
local other = { out_file = 'x', download_url = 'X' }
assert.same({ { out_file = 'x', download_url = 'X' } }, result)
common.download_files(ctx, {
    { out_file = 'a', download_url = 'A' },
    { out_file = 'b', download_url = 'B' },
})
common.download_files(ctx, {
    { out_file = 'c', download_url = 'C' },
    { out_file = 'd', download_url = 'D' },
    { out_file = 'e', download_url = 'E' },
})
";
    let path = "tests/common_spec.lua";
    let run = resolve(&[("common.lua", common), (path, spec)]);
    // Removing only the parameter annotation must invalidate the unchanged caller.
    let untyped = common.replace("---@param downloads DownloadItem[]\n", "");
    let edited = texts(&[("common.lua", &untyped), (path, spec)]);
    let next = check::run(&Lua, &edited, Some(&run));
    assert_eq!(next.summary.unfinished, 0);
    for (name, line, read, key) in [("out_file", 4, 20, 7), ("download_url", 3, 35, 23)] {
        assert_eq!(
            field_references(&run, "common.lua", line),
            [
                ("common.lua", 10, read),
                (path, 5, key),
                (path, 6, key),
                (path, 9, key),
                (path, 10, key),
                (path, 11, key),
            ]
        );
        let own = |run: &Run| {
            run.documents[path]
                .declarations
                .iter()
                .filter(|d| d.name == name)
                .count()
        };
        assert_eq!(own(&run), 2);
        assert_eq!(own(&next), 7);
    }
}

#[test]
fn only_direct_list_literals_with_an_unambiguous_element_field_link() {
    let main = "\
---@class Item
---@field label string
---@class Other
---@field label string

local M = {}
---@param rows Item[]
function M:send(rows) end
---@param rows Item[] | Other[]
local function either(rows) end
---@param rows (Item | Other)[]
local function mixed(rows) end
---@param rows (Item | unknown)[]
local function open(rows) end
local row = { label = 'local' }
M:send {
    { label = 'direct' },
    row,
    named = { label = 'named' },
    [index] = { label = 'computed' },
    wrap({ label = 'wrapped' }),
    { { label = 'nested' } },
}
M:send(nil, { { label = 'wrong position' } })
either { { label = 'either' } }
mixed { { label = 'shared' } }
open { { label = 'unknown' } }
";
    let run = resolve(&[("main.lua", main)]);
    assert_eq!(field_references(&run, "main.lua", 2), [("main.lua", 17, 7)]);
    assert!(field_references(&run, "main.lua", 4).is_empty());
    let keys = &run.documents["main.lua"].declarations;
    assert_eq!(keys.iter().filter(|d| d.name == "label").count(), 11);
}

#[test]
fn inline_callback_annotations_type_only_the_captured_parameter() {
    let options = "---@alias InstallOpts { force?: boolean }\n";
    let package = "\
---@class Package
local Package = {}
---@param opts? InstallOpts
function Package:install(opts, callback) end
";
    let main = "\
---@param opts? table<string, string | boolean>
local function run(opts)
  map(function(target) target.pkg:install { force = opts.force } end)
  map(
    ---@param target { pkg: Package, version: string? }
    function(target)
      return function()
        wait(function(target) target.pkg:install { force = opts.force } end)
        wait(function()
          target.pkg:install({
            force = opts.force,
          }, function() end)
        end)
      end
    end
  )
  ---@param target { pkg: Package }
  map(function(target) target.pkg:install { force = opts.force } end)
end
";
    let run = resolve(&[
        ("options.lua", options),
        ("package.lua", package),
        ("main.lua", main),
    ]);
    let main = &run.documents["main.lua"];
    let references = |path: &str, line: u32, column: u32| {
        let document = &run.documents[path];
        let definition = document
            .occurrences
            .iter()
            .find(|o| {
                o.is_definition
                    && (o.place.start_line + 1, o.place.start_column + 1) == (line, column)
            })
            .expect("definition");
        let symbol = &document.symbols[definition.symbol as usize];
        main.occurrences
            .iter()
            .filter(|o| !o.is_definition && &main.symbols[o.symbol as usize] == symbol)
            .map(|o| (o.place.start_line + 1, o.place.start_column + 1))
            .collect::<Vec<_>>()
    };
    assert_eq!(references("main.lua", 6, 14), [(5, 15), (10, 11)]);
    assert_eq!(references("main.lua", 5, 24), [(10, 18)]);
    assert_eq!(references("package.lua", 4, 18), [(10, 22)]);
    assert_eq!(references("options.lua", 1, 25), [(11, 13)]);
}

#[test]
fn a_param_after_an_argument_comma_types_only_the_immediate_callback() {
    let spawn = "---@class SpawnArgs\n---@field on_spawn fun()\n";
    let main = "\
stub(
    spawn,
    'bash', ---@param args SpawnArgs
    function(args) args.on_spawn() end,
    function(args) args.on_spawn() end
)
stub(spawn, 'pwsh',
    ---@param args SpawnArgs
    function(args) args.on_spawn() end)
stub( ---@param args SpawnArgs
    function(args) args.on_spawn() end)
stub('wrapped', ---@param args SpawnArgs
    wrap(function(args) args.on_spawn() end))
local a, b = 1, ---@param args SpawnArgs
    function(args) args.on_spawn() end
";
    let run = resolve(&[("spawn.lua", spawn), ("main.lua", main)]);
    assert_eq!(
        field_references(&run, "spawn.lua", 2),
        [("main.lua", 4, 25), ("main.lua", 9, 25)]
    );
}

#[test]
fn argument_keys_can_refer_to_typed_defaults_on_the_class_table() {
    let settings = "\
---@class Settings
---@field enabled boolean
local defaults = {
    ---@type 'prepend' | 'append'
    PATH = 'prepend',
    ---@type boolean
    enabled = true,
}
return { current = defaults }
";
    let app = "\
local settings = require 'settings'
local M = {}
---@param opts { PATH: string }
function M:set_env(opts) end
---@param config Settings?
function M.setup(config)
    M:set_env { PATH = settings.current.PATH }
end
return M
";
    let main = "\
local app = require 'app'
app.setup { PATH = 'prepend', enabled = false }
app.setup { PATH = 'append' }
local env = { PATH = 'other' }
";
    let run = resolve(&[
        ("settings.lua", settings),
        ("app.lua", app),
        ("main.lua", main),
    ]);
    assert_eq!(
        names(&run, "settings.lua"),
        "\
1: =@class/Settings#
2: =@class/Settings#enabled.
5: =@class/Settings#PATH.
7: @class/Settings#enabled.
9: =settings.lua/return#current."
    );
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: app.lua/
2: app.lua/M#setup(). @class/Settings#PATH. @class/Settings#enabled.
3: app.lua/M#setup(). @class/Settings#PATH.
4: =main.lua/env#PATH."
    );
    assert!(names(&run, "app.lua").ends_with(
        "7: app.lua/M#set_env(). app.lua/@type#PATH. settings.lua/return#current. @class/Settings#PATH."
    ));
}

#[test]
fn nested_arguments_follow_the_class_default_table_not_the_key_name() {
    let settings = "\
---@class Settings
local defaults = {
    pip = {
        install_args = {},
        upgrade_pip = false,
    },
    npm = {
        install_args = {},
    },
}
local M = { current = defaults }
---@param opts Settings
function M.set(opts) end
return M
";
    let parser = "\
local settings = require 'settings'
---@class ParsedSource
local parsed = {
    pip = {
        extra_args = settings.current.pip.install_args,
    },
}
---@param source ParsedSource
local function install(source) end
return { install = install }
";
    let spec = "\
local settings = require 'settings'
settings.set { pip = { install_args = { '--proxy' }, upgrade_pip = true } }
settings.set { ['pip'] = ({ install_args = {} }) }
settings.set { npm = { install_args = {} } }
require('parser').install { pip = { extra_args = {} } }
check { pip = { install_args = {} } }
local unrelated = { pip = { install_args = {} } }
settings.set { pip = wrap { install_args = {} } }
settings.set { pip = { { install_args = {} } } }
---@class Other
---@param opts Settings | Other
local function either(opts) end
either { pip = { install_args = {} } }
";
    let path = "tests/pypi_spec.lua";
    let run = resolve(&[
        ("settings.lua", settings),
        ("parser.lua", parser),
        (path, spec),
    ]);
    assert_eq!(
        field_references(&run, "settings.lua", 4),
        [("parser.lua", 5, 43), (path, 2, 24), (path, 3, 29)]
    );
    assert_eq!(field_references(&run, "settings.lua", 5), [(path, 2, 54)]);
    assert_eq!(field_references(&run, "settings.lua", 8), [(path, 4, 24)]);
    assert_eq!(field_references(&run, "parser.lua", 4), [(path, 5, 29)]);
    assert_eq!(field_references(&run, "parser.lua", 5), [(path, 5, 37)]);
}

#[test]
fn nested_defaults_need_a_unique_literal_key_at_every_step() {
    let main = "\
---@param opts Options
local function setup(opts) end
setup { ui = { icons = { active = 'yes' } } }
";
    let defaults = "---@class Options\nlocal defaults = { ui = { icons = { active = 'x' } } }";
    let files = |defaults: &str, other: &str| {
        texts(&[
            ("defaults.lua", defaults),
            ("other.lua", other),
            ("main.lua", main),
        ])
    };
    let before = run(&Lua, &files(defaults, ""), None);
    assert_eq!(before.summary.unfinished, 0);
    assert!(names(&before, "main.lua").ends_with(
        "3: @class/Options#ui. defaults.lua/defaults#ui#icons. defaults.lua/defaults#ui#icons#active."
    ));
    // A change to the default alone must detach the unchanged argument.
    for (edited, other) in [
        (defaults.replace("ui =", "ui = {}, ui ="), ""),
        (defaults.replace("icons =", "icons = {}, icons ="), ""),
        (defaults.replace("active =", "active = nil, active ="), ""),
        (format!("{defaults}\ndefaults.ui.icons = {{}}"), ""),
        (defaults.replace("ui =", "[key] = {}, ui ="), ""),
        (defaults.replace("icons =", "icons = wrap"), ""),
        (
            "local other = { active = 'x' }\n---@class Options\nlocal defaults = { ui = { icons = other } }".to_owned(),
            "",
        ),
        (
            defaults.to_owned(),
            "---@param o Options\nlocal function edit(o) o.ui.icons.active = 'no' end",
        ),
        (defaults.replace("---@class Options", ""), ""),
        (defaults.to_owned(), "---@class Options\nlocal other = {}"),
        (defaults.to_owned(), "---@alias Options string"),
    ] {
        let files = files(&edited, other);
        let after = run(&Lua, &files, Some(&before));
        assert_eq!(after.summary.unfinished, 0);
        let document = &after.documents["main.lua"];
        assert!(
            document.declarations.iter().any(|d| d.name == "active"),
            "{edited}\n{other}\n{document}"
        );
        assert_eq!(after.documents, run(&Lua, &files, None).documents);
    }
}

#[test]
fn a_copy_and_merge_must_preserve_the_same_class_to_resolve_a_read() {
    let settings = "\
---@class Settings
local defaults = {
    ---@type string
    PATH = 'prepend',
}
local M = {}
M.defaults = defaults
M.current = M.defaults
---@param opts Settings
function M.set(opts)
    M.current = vim.tbl_deep_extend('force', vim.deepcopy(M.current), opts)
end
return M
";
    let path = |settings: &str| {
        let main = "local settings = require 'settings'\nprint(settings.current.PATH)\n";
        last(&[("settings.lua", settings), ("main.lua", main)], "PATH")
    };
    assert_eq!(path(settings), "@class/Settings#PATH.");
    for changed in [
        settings.replace("opts Settings", "opts unknown"),
        settings.replace("opts Settings", "opts { PATH: string }"),
        settings.replace("vim.deepcopy(M.current)", "opaque(M.current)"),
        settings.replace("vim.tbl_deep_extend", "other.tbl_deep_extend"),
        format!("vim.deepcopy = other.copy\n{settings}"),
    ] {
        assert_eq!(path(&changed), "frigg open lua . PATH.", "{changed}");
    }
}

#[test]
fn only_unambiguous_typed_class_keys_supply_defaults() {
    let main = "\
---@param opts Settings
local function setup(opts) end
setup { PATH = 'append' }
";
    let typed = "---@class Settings\nlocal defaults = {\n---@type string\nPATH = 'prepend' }";
    for (settings, other) in [
        (
            "---@class Settings\nlocal defaults = { PATH = 'prepend' }",
            "",
        ),
        (
            "---@class Settings\nlocal defaults = {\n---@type unknown\nPATH = nil }",
            "",
        ),
        (
            "---@class Settings\nlocal defaults = {}\n---@type string\ndefaults.PATH = 'prepend'",
            "",
        ),
        (
            "---@class Settings\nlocal defaults = {\n---@type string\nPATH = 'a', PATH = 'b' }",
            "",
        ),
        (typed, "---@class Settings\nlocal other = {}"),
        (typed, "---@alias Settings string"),
    ] {
        let run = resolve(&[
            ("settings.lua", settings),
            ("other.lua", other),
            ("main.lua", main),
        ]);
        let document = &run.documents["main.lua"];
        assert!(
            document.declarations.iter().any(|d| d.name == "PATH"),
            "{settings}\n{other}\n{document}"
        );
    }
}

#[test]
fn argument_keys_need_a_unique_annotated_parameter_at_the_call_position() {
    let text = "\
---@class Options
---@field flag boolean
---@class Other
---@field flag boolean

local M = {}
---@param options Options
function M:use(options) end
---@param options Other
local function other(options) end
---@param options Options|Other
local function either(options) end
M:use { flag = true }
M.use(M, { ['flag'] = false })
M.use({ flag = true })
M:use(nil, { flag = true })
M:use(adapt({ flag = true }))
either({ flag = true })
local f = choose and other or M.use
f({ flag = true })
---@param options Options
---@overload fun(options: Other)
local function overloaded(options) end
overloaded({ flag = true })
local function replace(options)
  ---@type Other
  options = {}
end
replace({ flag = true })
---@class Product
local product = unknown({ flag = true })
print(product.flag)
";
    let run = resolve(&[("main.lua", text)]);
    let document = &run.documents["main.lua"];
    let names = names(&run, "main.lua");
    let linked = "main.lua/M#use(). @class/Options#flag.";
    assert!(
        names.contains(&format!("13: {linked}\n14: {linked}")),
        "{names}"
    );
    // Only the two calls above should borrow an identity. Each other key is its own.
    let flags = document.declarations.iter().filter(|d| d.name == "flag");
    assert_eq!(flags.count(), 10, "{names}");
    assert!(names.ends_with("32: ?flag"), "{names}");
}

#[test]
fn typed_module_functions_implement_their_fields_without_sharing_a_definition() {
    let types = "\
---@class NpmProvider
---@field get_all_versions? async fun(pkg: string): Result
---@class PyPiProvider
---@field get_all_versions? async fun(pkg: string): Result
---@class Provider
---@field npm? NpmProvider
---@field pypi? PyPiProvider
";
    let mut files = texts(&[
        ("types.lua", types),
        (
            "client.lua",
            "---@type NpmProvider\nreturn { get_all_versions = function(pkg) end }",
        ),
        (
            "pypi.lua",
            "local function get_all_versions(pkg) end\n---@type PyPiProvider\nreturn { get_all_versions = get_all_versions }",
        ),
        (
            "registry.lua",
            "\
---@type Provider
return {
    npm = { get_all_versions = function(pkg) end },
    pypi = { get_all_versions = function(pkg) end },
}",
        ),
        (
            "other.lua",
            "return { get_all_versions = function(pkg) end }",
        ),
        (
            "main.lua",
            "require('client').get_all_versions()\nrequire('registry').npm.get_all_versions()",
        ),
    ]);
    let before = run(&Lua, &files, None);
    assert_eq!(before.summary.unfinished, 0);
    let method = |snapshot: &Run, path: &str, index: usize| {
        let doc = &snapshot.documents[path];
        let mut methods = doc
            .declarations
            .iter()
            .filter(|d| d.name == "get_all_versions");
        let method = methods.nth(index).expect("function definition");
        let symbol = |id: u32| doc.symbols[id as usize].clone();
        let targets = method
            .implements
            .iter()
            .copied()
            .map(symbol)
            .collect::<Vec<_>>();
        (symbol(method.symbol), targets)
    };
    let npm = method(&before, "types.lua", 0).0;
    let pypi = method(&before, "types.lua", 1).0;
    let client = method(&before, "client.lua", 0);
    let registry = method(&before, "registry.lua", 0);
    assert_ne!(npm, pypi);
    assert_eq!(client.1, registry.1);
    assert_eq!(registry.1, [npm]);
    let exported = method(&before, "pypi.lua", 0);
    let local = method(&before, "pypi.lua", 1);
    assert_ne!(exported.0, local.0);
    assert!(local.1.is_empty());
    assert_eq!(exported.1, method(&before, "registry.lua", 1).1);
    assert_eq!(exported.1, [pypi]);
    assert!(method(&before, "other.lua", 0).1.is_empty());
    assert_ne!(client.0, registry.0);
    let main = &before.documents["main.lua"];
    for (line, target) in [(0, client.0), (1, registry.0)] {
        let call = main
            .occurrences
            .iter()
            .rev()
            .find(|o| o.place.start_line == line)
            .expect("call");
        assert_eq!(main.symbols[call.symbol as usize], target);
    }

    // Only the contract changed. Its ambiguous field no longer constrains the nested table.
    files.insert(
        "types.lua".into(),
        types.replace("npm? NpmProvider", "npm? NpmProvider|PyPiProvider"),
    );
    let edited = run(&Lua, &files, Some(&before));
    assert!(method(&edited, "registry.lua", 0).1.is_empty());
    assert_eq!(edited.documents, run(&Lua, &files, None).documents);
}

#[test]
fn a_return_annotation_links_callback_keys_independently_of_the_typed_list() {
    let common = "\
---@class DownloadItem
---@field download_url string
---@field out_file string
";
    let download = "\
---@type DownloadItem[]
local downloads = map(function(pair)
    ---@type DownloadItem
    return {
        out_file = pair[1],
        download_url = pair[2],
    }
end, pairs)
local item = downloads[1]
print(item.out_file, item.download_url)
";
    let path = "download.lua";
    let before = resolve(&[("common.lua", common), (path, download)]);
    let untyped = download.replace("---@type DownloadItem\n", "\n");
    let files = texts(&[("common.lua", common), (path, &untyped)]);
    let after = run(&Lua, &files, Some(&before));
    assert_eq!(after.summary.unfinished, 0);
    for (field, key, read) in [(3, 5, 12), (2, 6, 27)] {
        assert_eq!(
            field_references(&before, "common.lua", field),
            [(path, key, 9), (path, 10, read)]
        );
        assert_eq!(
            field_references(&after, "common.lua", field),
            [(path, 10, read)]
        );
    }
}

#[test]
fn a_statement_type_only_constrains_the_matching_return_literal() {
    let text = "\
---@class First
---@field name string
---@class Second
---@field name string

---@return First|Second, Second
local function pair(flag)
    if flag then
        ---@type First
        return { name = 'a' }, { name = 'b' }
    end
    return { name = 'c' }, { name = 'd' }
end
local function other(flag)
    if flag then
        ---@type First|Second
        return { name = 'ambiguous' }
    end
    ---@type First
    return wrap({ name = 'wrapped' }), { name = 'extra' }
end
";
    let run = resolve(&[("main.lua", text)]);
    assert_eq!(
        field_references(&run, "main.lua", 2),
        [("main.lua", 10, 18)]
    );
    assert_eq!(
        field_references(&run, "main.lua", 4),
        [("main.lua", 10, 34), ("main.lua", 12, 30)]
    );
}

#[test]
fn returned_keys_refer_to_fields_and_only_the_values_refer_to_local_functions() {
    let text = "\
---@class Feature.SourceNode
---@field range fun()
---@field stringRange fun()

---@return Feature.SourceNode
local function sourceNode()
    local function nodeRange() end
    local function stringRange() end
    return {
        range = nodeRange,
        stringRange = stringRange,
    }
end
sourceNode().stringRange()
";
    let run = resolve(&[("main.lua", text)]);
    let document = &run.documents["main.lua"];
    // Include lexical locals, which `names` omits. Check every occurrence a rename would see.
    let occurrences = |line: u32, column: u32| {
        let definition = document
            .occurrences
            .iter()
            .find(|o| {
                o.is_definition
                    && o.place.start_line + 1 == line
                    && o.place.start_column + 1 == column
            })
            .expect("definition");
        document
            .occurrences
            .iter()
            .filter(|o| o.symbol == definition.symbol)
            .map(|o| {
                (
                    o.place.start_line + 1,
                    o.place.start_column + 1,
                    o.is_definition,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(occurrences(8, 20), [(8, 20, true), (11, 23, false)]);
    assert_eq!(
        occurrences(3, 11),
        [(3, 11, true), (11, 9, false), (14, 14, false)]
    );
    assert_eq!(occurrences(7, 20), [(7, 20, true), (10, 17, false)]);
    assert_eq!(occurrences(2, 11), [(2, 11, true), (10, 9, false)]);
}

#[test]
fn only_the_matching_return_position_can_supply_a_declared_key() {
    let types = "\
---@class First
---@field run fun()
---@class Second
---@field run fun()
---@class Empty
";
    let pair = "\
---@return First, Second
local function pair(work)
  return { run = work }, { run = work }
end
";
    let main = "\
local function run() end
---@return First
local function wrap()
  local function nested() return { run = run } end
  return adapt({ run = run })
end
---@return First|Second
local function either() return { run = run } end
---@return Empty
local function missing() return { run = run } end
return { ['run'] = run }
";
    let run = resolve(&[("types.lua", types), ("pair.lua", pair), ("main.lua", main)]);
    assert_eq!(
        names(&run, "pair.lua"),
        "\
1: @class/First# @class/Second#
3: @class/First#run(). @class/Second#run()."
    );
    let document = &run.documents["main.lua"];
    // One local function and five distinct literal keys, none of them re-exports.
    let declarations = document.declarations.iter().filter(|d| d.name == "run");
    assert_eq!(declarations.count(), 6, "{document}");
}

#[test]
fn indexed_initializers_refer_to_the_annotated_element_fields() {
    let run = resolve(&[
        (
            "calls.lua",
            "\
---@alias Feature.Hint { offset: integer }
---@param hints Feature.Hint[]
local function append(hints, at)
  hints[#hints+1] = { offset = at }
end
",
        ),
        (
            "main.lua",
            "\
---@type Feature.Hint[]
local hints = {}
hints[1] = { offset = 1 }
for _, hint in ipairs(hints) do print(hint.offset) end
",
        ),
    ]);
    assert_eq!(
        names(&run, "calls.lua"),
        "\
1: =@class/Feature.Hint# =calls.lua/@type#offset.
2: @class/Feature.Hint#
4: calls.lua/@type#offset."
    );
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: @class/Feature.Hint#
3: calls.lua/@type#offset.
4: calls.lua/@type#offset."
    );
}

#[test]
fn indexed_field_initializers_link_the_keys_but_not_their_values() {
    let types = "\
---@class Keybind
---@field key string
---@field effect string
---@class Node
---@field key string
---@field effect string
---@class Output
---@field keybinds Keybind[]
";
    let main = "\
---@param output Output
---@param node Node
local function render(output, node)
    output.keybinds[#output.keybinds + 1] = {
        key = node.key,
        effect = node.effect,
    }
    local item = output.keybinds[1]
    print(item.key, item.effect)
    ---@type Node
    output.keybinds[2] = { key = 'override' }
end
";
    let path = "render.lua";
    let before = resolve(&[("types.lua", types), (path, main)]);
    assert_eq!(
        field_references(&before, "types.lua", 2),
        [(path, 5, 9), (path, 9, 16)]
    );
    assert_eq!(
        field_references(&before, "types.lua", 3),
        [(path, 6, 9), (path, 9, 26)]
    );
    assert_eq!(
        field_references(&before, "types.lua", 5),
        [(path, 5, 20), (path, 11, 28)]
    );
    assert_eq!(field_references(&before, "types.lua", 6), [(path, 6, 23)]);

    // Changing only the field annotation must detach both keys in the unchanged caller.
    for ty in [
        "Keybind[] | unknown",
        "Keybind[] | Node[]",
        "(Keybind | Node)[]",
        "table<string, Keybind>",
        "Keybind[]\n---@field keybinds Keybind[]",
    ] {
        let edited = texts(&[("types.lua", &types.replace("Keybind[]", ty)), (path, main)]);
        let after = run(&Lua, &edited, Some(&before));
        assert_eq!(after.summary.unfinished, 0);
        let keys = after.documents[path]
            .declarations
            .iter()
            .filter(|d| matches!(d.name.as_str(), "key" | "effect"));
        assert_eq!(keys.count(), 2, "{ty}");
        assert_eq!(after.documents, run(&Lua, &edited, None).documents);
    }
}

#[test]
fn indexed_initializers_need_an_unambiguous_element_annotation() {
    let types = "\
---@alias Hint { offset: integer }
---@alias Other { text: string }
---@alias Either Hint|Other
---@class Output
---@field hints Hint[]
---@class Alternate
---@field hints Hint[]
";
    let main = "\
---@type Hint[]
local hints = {}
hints[key] = { offset = 1 }
hints.meta = { offset = 2 }
hints[1] = adapt({ offset = 3 })
---@type Other[]
local other = {}
other[1] = { offset = 4 }
---@type Other
hints[2] = { offset = 5 }
---@type Either[]
local either = {}
either[1] = { offset = 6 }
---@return Hint[]
local function build()
  local hints = {}
  hints[1] = { offset = 7 }
  hints[#hints+1] = { offset = 8 }
  return hints
end
---@type Output
local output = {}
output.hints[key] = { offset = 9 }
output.hints[1] = adapt({ offset = 10 })
local inferred = output
inferred.hints[1] = { offset = 11 }
---@type unknown
local open = output
open.hints[1] = { offset = 12 }
---@type Output|Alternate
local both
both.hints[1] = { offset = 13 }
";
    let run = resolve(&[("types.lua", types), ("main.lua", main)]);
    let document = &run.documents["main.lua"];
    // Each literal must still declare its own key, not borrow another's identity.
    let offsets = document.declarations.iter().filter(|d| d.name == "offset");
    assert_eq!(offsets.count(), 13, "{document}");
}

#[test]
fn what_the_code_does_not_settle_stays_open() {
    let run = resolve(&[
        (
            "a.lua",
            "function shared() end\nfunction only() end\nstate = { on = 1 }\n",
        ),
        (
            "b.lua",
            "function shared() end\nlocal M = {}\nfunction M.start() end\nreturn M\n",
        ),
        (
            "c.lua",
            "\
shared()
only()
print(state.on)
local function run(it, flag)
  it.start()
  local one = flag and { start = 1 } or { start = 2 }
  return one.start
end
x += state.on
local sizes = { [state] = 1, only = 2 }
print(sizes.state, sizes.only)
",
        ),
        ("d_spec.lua", "require('b').stop = function() end\n"),
        ("e_spec.lua", "local b = require('b') b.start() b.stop()\n"),
    ]);
    assert_eq!(
        names(&run, "c.lua"),
        "\
1: ?shared
2: a.lua/_G#only().
3: a.lua/_G#state. a.lua/state#on.
5: ?start
6: =c.lua/run().one#start. =c.lua/run().one[1]#start.
7: ?start
9: ?state ?on
10: a.lua/_G#state. =c.lua/sizes#only.
11: ?state c.lua/sizes#only."
    );
    assert_eq!(
        names(&run, "e_spec.lua"),
        "1: b.lua/ b.lua/M#start(). ?stop"
    );
}

#[test]
fn optional_calls_refer_to_the_name_without_the_question_mark() {
    let text = "\
---@param parameterLabels? fun(prefix: string, parts: string[])
local function render(parameterLabels, prefix, parts)
  local labels = parameterLabels?(prefix, parts)
  local function parameterLabels?() end
  print(parameterLabels?)
  parameterLabels? ()
  parameterLabels??()
end
local t = {}
function t.run() end
t.run?()
t:run?()
t?.run?()
print(t.run?, t['run?'])
";
    let run = resolve(&[("main.lua", text)]);
    let document = &run.documents["main.lua"];
    let lines = text.lines().collect::<Vec<_>>();
    let occurrences = |name: &str| {
        let target = document
            .declarations
            .iter()
            .find(|d| d.name == name)
            .expect("declaration");
        document
            .occurrences
            .iter()
            .filter(|o| o.symbol == target.symbol)
            .map(|o| {
                let p = o.place;
                let line = lines[p.start_line as usize];
                assert_eq!(&line[p.start_column as usize..p.end_column as usize], name);
                (p.start_line + 1, o.is_definition)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        occurrences("parameterLabels"),
        [(1, false), (2, true), (3, false)]
    );
    assert_eq!(
        occurrences("parameterLabels?"),
        [(4, true), (5, false), (6, false)]
    );
    assert_eq!(
        occurrences("run"),
        [(10, true), (11, false), (12, false), (13, false)]
    );
}

#[test]
fn optional_fields_follow_the_bound_receiver() {
    let run = resolve(&[(
        "main.lua",
        "\
---@class (shape) Parser.Options
---@field flags? string[]
---@field fallback? string[]

---@class Other
---@field flags? string[]

---@param opts? Parser.Options
---@param either Parser.Options|Other
local function parse(opts, either)
  for _, flag in ipairs(opts?.flags or opts?.fallback or {}) do end
  print(opts??.flags, opts? .fallback, opts?.3flags)
  local opts = either
  print(opts?.flags)
end
",
    )]);
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: =@class/Parser.Options#
2: =@class/Parser.Options#flags.
3: =@class/Parser.Options#fallback.
5: =@class/Other#
6: =@class/Other#flags.
8: @class/Parser.Options#
9: @class/Parser.Options# @class/Other#
11: @class/Parser.Options#flags. @class/Parser.Options#fallback.
14: ?flags"
    );
}

#[test]
fn optional_access_keeps_only_the_intact_receiver() {
    // The module name still has to be the third argument to xpcall.
    let run = resolve(&[
        (
            "api.lua",
            "local M = {}\nfunction M.lookup(key) end\nreturn M\n",
        ),
        (
            "main.lua",
            "\
local m = require('api')
xpcall(require, m.lookup(key)[1]?.handler, 'api')
check(m.lookup(,)[1]?.handler)
check(m.lookup(key)[1]other.handler)
check(m.lookup(key)[1]?.?)
",
        ),
    ]);
    assert_eq!(
        names(&run, "main.lua"),
        "\
1: api.lua/
2: api.lua/M#lookup(). api.lua/
3: ?m ?lookup
4: ?m ?lookup
5: ?m ?lookup"
    );
}

/// Symbol at the last occurrence of `name` in `main.lua`.
fn last(files: &[(&str, &str)], name: &str) -> String {
    let run = run(&Lua, &texts(files), None);
    let (_, text) = files
        .iter()
        .find(|(path, _)| *path == "main.lua")
        .expect("a main.lua");
    let lines = text.lines().collect::<Vec<_>>();
    let is_name = |line: u32, start: u32, end: u32| {
        lines[line as usize].get(start as usize..end as usize) == Some(name)
    };
    let document = &run.documents["main.lua"];
    let found = document.occurrences.iter().rev().find(|occurrence| {
        let place = occurrence.place;
        is_name(place.start_line, place.start_column, place.end_column)
    });
    let found = found.expect("the name in main.lua");
    let symbol = document.symbols[found.symbol as usize].as_str();
    symbol.trim_start_matches("frigg lua . . ").replace('`', "")
}

/// The first candidate need not be the runtime target.
#[test]
fn one_of_several_candidates_is_not_certain() {
    let cases = [
        (
            "one of two parents",
            "\
local A, B = {}, {}
function A.run() end
function B.run() end
local M = setmetatable({}, { __index = unix and A or B })
M.run()
",
        ),
        (
            "a parent for each branch",
            "\
local A, B = {}, {}
function A.run() end
function B.run() end
local function make(it, flag)
  if flag then setmetatable(it, { __index = A }) else setmetatable(it, { __index = B }) end
  return it
end
make({}).run()
",
        ),
        (
            "one of two new tables",
            "\
local function make(flag)
  if flag then return { run = function() end } end
  return { run = function() end }
end
local it = make()
it.run()
",
        ),
        (
            "one of more than can be told apart",
            "\
local A, B, C, D, E = {}, {}, {}, {}, {}
function A.run() end
local function pick(n) return n == 1 and A or n == 2 and B or n == 3 and C or n == 4 and D or E end
local it = pick(...) or { run = function() end }
it.run()
",
        ),
        (
            "a function that its name does not describe",
            "\
local Pool = {}
Pool.__index = Pool
function Pool.new(make) return setmetatable({ make = make }, Pool) end
function Pool:create() return self.make() end
function Pool:run() end
Pool.new(function() return {} end):create():run()
",
        ),
        (
            "all results of the last call",
            "\
local A, B = {}, {}
function A.run() end
function B.run() end
local function second() return true, B end
local function both(flag)
  if flag then return true, A end
  return second()
end
local _, it = both()
it.run()
",
        ),
        (
            "all results of a call at the end of a table",
            "\
local A, B = {}, {}
function A.run() end
function B.run() end
local function both() return A, B end
local list = { both() }
list[2].run()
",
        ),
        (
            "a computed name",
            "\
local Base = {}
function Base.run() end
local M = setmetatable({}, { __index = Base })
for _, name in ipairs({ 'run' }) do M[name] = function() end end
M.run()
",
        ),
        (
            "a child with another value",
            "\
local Base = { it = { run = 1 } }
Base.__index = Base
local M = setmetatable({}, Base)
M.it = { run = 2 }
print(M.it.run)
",
        ),
        (
            "another way to call a function",
            "\
---@class A
---@field run fun()
---@class B
---@field run fun()
---@return A
---@overload fun(name: string): B
local function get(it) return it end
get('b').run()
",
        ),
        (
            "a class that turns up late",
            "\
local A = {}
A.__index = A
function A:run() end
local Kind = flag and require('render').it or A
local function new() return setmetatable({}, Kind) end
new():run()
",
        ),
    ];
    let render = ("render.lua", "return { it = require('gpu') }\n");
    let gpu = "local G = {}\nG.__index = G\nfunction G:run() end\nreturn G\n";
    for (case, text) in cases {
        let files = [("main.lua", text), render, ("gpu.lua", gpu)];
        assert_eq!(last(&files, "run"), "frigg open lua . run.", "{case}");
    }
}

#[test]
fn what_files_say_differently_is_not_certain() {
    let open = |name: &str, files: &[(&str, &str)]| {
        let expected = format!("frigg open lua . {name}.");
        assert_eq!(last(files, name), expected, "{files:?}");
    };
    let shapes = "---@alias Shape { size: number }\n";
    let main = "---@alias Shape { size: string }\n---@type Shape\nlocal it\nprint(it.size)\n";
    open("size", &[("a.lua", shapes), ("main.lua", main)]);

    // `original` may capture another module's hook before the local replacement.
    let hook = "local original = hook\nfunction hook() end\noriginal()\n";
    let main = format!("{hook}hook()\n");
    open(
        "hook",
        &[("a.lua", "function hook() end\n"), ("main.lua", &main)],
    );
    // A shared scalar is not a competing function definition.
    let main = "score = 1\nscore = score + 1\n";
    let files = [("a.lua", "score = 2\n"), ("main.lua", main)];
    assert_eq!(last(&files, "score"), "main.lua/_G#score.");

    let logger = "local M = {}\nM.it = { run = 1 }\nreturn M\n";
    let main = "local M = require('a')\nM.it = { run = 2 }\nprint(M.it.run)\n";
    open("run", &[("a.lua", logger), ("main.lua", main)]);

    // Environment changes redirect apparent globals into another table.
    for start in [
        "local M = {}\nsetfenv(1, M)\n",
        "local setfenv = setfenv\nlocal M = {}\nsetfenv(1, M)\n",
        "local M = {}\n_ENV = M\n",
        "module('a', package.seeall)\n",
    ] {
        let text = format!("{start}function run() end\n");
        open("run", &[("a.lua", &text), ("main.lua", "run()\n")]);
    }
}

#[test]
fn tables_of_one_kind_have_their_own_fields() {
    let siblings = "\
local Base = {}
function Base.name() end
local dogs = { __index = Base }
local cats = { __index = Base }
local function dog() return setmetatable({ run = function() end }, dogs) end
local function cat() return setmetatable({ run = function() end }, cats) end
dog().name()
cat().run()
";
    let files = [("main.lua", siblings)];
    assert_eq!(last(&files, "name"), "main.lua/Base#name().");
    assert_eq!(last(&files, "run"), "main.lua/cats#run().");
    // Only the expression before the comment has the type.
    let cast = "\
---@class Node
---@field name string
---@class Text
---@field name string
---@param it Node
---@return Text
local function text_of(it) return it end
local text = text_of(any --[[@as Node]])
print(text.name)
";
    assert_eq!(last(&[("main.lua", cast)], "name"), "@class/Text#name.");
}

#[test]
fn a_module_is_certain_only_if_no_other_file_can_be_meant() {
    let open = "frigg open lua . size.";
    let util = "return { size = 1 }\n";
    let ask = "local it = require('util')\nprint(it.size)\n";
    let near = "local path = (...):match('(.-)[^%.]+$')\nprint(require(path .. 'util').size)\n";
    let plugin =
        "local function load(name)\n  print(require('plugins.' .. name .. '.util').size)\nend\n";
    let own = "util.lua/return#size.";
    assert_eq!(last(&[("main.lua", near), ("util.lua", util)], "size"), own);
    assert_eq!(
        last(&[("main.lua", plugin), ("util.lua", util)], "size"),
        open
    );

    // A test named after the module it imports must not shadow a strict search path.
    let mut configured = [
        (
            ".luarc.json",
            r#"{"runtime":{"path":["script/?.lua"],"pathStrict":true}}"#,
        ),
        ("script/util.lua", util),
        ("test/util.lua", ask),
    ];
    assert_eq!(
        names(&resolve(&configured), "test/util.lua"),
        "1: script/util.lua/\n2: script/util.lua/return#size."
    );
    configured[0].1 = r#"{"runtime.path":["script/?.lua","test/?.lua"],"runtime.pathStrict":true}"#;
    assert!(names(&resolve(&configured), "test/util.lua").contains("?size"));

    // A late search root can invalidate an otherwise unique match.
    let mut files = vec![("main.lua".to_owned(), ask.to_owned())];
    for number in 0..80 {
        let path = format!("package.path = 'd{number:02}/?.lua;' .. package.path\n");
        files.push((format!("d{number:02}/path{number}.lua"), path));
    }
    files.push(("d00/util.lua".to_owned(), util.to_owned()));
    let borrowed = |files: &[(String, String)], expected: &str| {
        let files = files.iter().map(|(path, text)| (&**path, &**text));
        let files = files.collect::<Vec<_>>();
        assert_eq!(last(&files, "size"), expected);
    };
    borrowed(&files, "d00/util.lua/return#size.");
    files.push(("d79/util.lua".to_owned(), util.to_owned()));
    borrowed(&files, open);

    // Rockspec paths are relative to the package, not necessarily the manifest directory.
    let manifest = "build = { modules = { util = 'src/util.lua' } }\n";
    let run = resolve(&[
        ("packages/a/a-1.rockspec", manifest),
        ("packages/a/src/util.lua", util),
        ("packages/a/spec/x.lua", ask),
        ("src/util.lua", util),
    ]);
    assert_eq!(
        names(&run, "packages/a/spec/x.lua"),
        "1: packages/a/src/util.lua/\n2: packages/a/src/util.lua/return#size."
    );
}

/// Matching each parameter against all annotations exhausts the file budget.
/// The missing facts must not make declarations in other files appear unique.
#[test]
fn an_unreadable_file_leaves_open_what_it_could_say() {
    let count = 6_000;
    let lines = (0..count).map(|number| format!("---@param p{number} T\n"));
    let parameters = (0..count)
        .map(|number| format!("p{number}"))
        .collect::<Vec<_>>();
    let unreadable =
        lines.collect::<String>() + &format!("local function f({}) end\n", parameters.join(","));
    let unreadable = ("z.lua", unreadable);
    let files = [
        (
            "a.lua",
            "\
function only() end
local M, P, A = {}, {}, {}
function M.f() end
function P.up() end
function A.run() end
M.f()
M.list = { A }
M.one = A
M.kid = setmetatable({}, { __index = P })
---@alias Shape { size: number }
return M
",
        ),
        (
            "b.lua",
            "\
only()
local z = require('z')
z.f()
local M = require('a')
M.f()
M.list[1].run()
M.one.run()
M.kid.up()
---@type Shape
local shape
print(shape.size)
",
        ),
        (unreadable.0, &*unreadable.1),
    ];
    let run = run(&Lua, &texts(&files), None);
    assert_eq!(run.summary.unfinished, 1);
    assert!(names(&run, "a.lua").contains("\n6: a.lua/M#f().\n"));
    assert_eq!(
        names(&run, "b.lua"),
        "\
1: ?only
2: z.lua/
3: ?f
4: a.lua/
5: a.lua/M#f().
6: a.lua/M#list. ?run
7: a.lua/M#one. ?run
8: a.lua/M#kid. ?up
9: @class/Shape#
11: ?size"
    );
}

#[test]
fn hostile_code_ends() {
    let resolve_all = |text: String| {
        let files = [("a.lua", "function first() end\n"), ("main.lua", &*text)];
        run(&Lua, &texts(&files), None).summary.unfinished
    };
    // Cyclic and transitive `self` references must terminate.
    let chain = |number| format!("function t{}:f() t{number} = self end\n", number + 1);
    for text in [
        "function Window:OnLoad() Window = self end\nlocal w = Window:new()\nw:Show()\n".to_owned(),
        "local a, b\nfunction b:f() a = self end\nfunction a:g() b = self end\na()\nb.new()\n"
            .to_owned(),
        (0..20_000).map(chain).collect::<String>() + "t0.y()\n",
    ] {
        assert_eq!(resolve_all(text), 0);
    }
    // Repeated list expansion and parameter substitution stress the work budget.
    let returns = format!("---@return {}A\nlocal x = ", "A,".repeat(40_000));
    resolve_all(returns + &["function() end"; 5_000].join(" or ") + "\n");
    let parameters = (0..3_000)
        .map(|number| format!("a{number}"))
        .collect::<Vec<_>>();
    let links = parameters
        .iter()
        .map(|name| format!("setmetatable({name}, m)\n"));
    let function = format!(
        "local m = {{}}\nlocal function f({})\n",
        parameters.join(",")
    );
    let text = function + &links.collect::<String>() + "end\n" + &"x = f()\n".repeat(5_000);
    assert_eq!(resolve_all(text), 1);
}

const PARTS: &[(&str, &[&[&str]])] = &[
    (
        "pack-1.rockspec",
        &[&[
            "build = { modules = { ['pack.base'] = 'src/base.lua' } }\n",
            "build = { modules = { ['pack.base'] = 'src/other.lua' } }\n",
        ]],
    ),
    (
        ".luarc.json",
        &[&[
            "{ \"runtime.path\": [\"src/?.lua\"] }\n",
            "{ \"runtime.path\": [\"lib/?.lua\"] }\n",
        ]],
    ),
    (
        "src/base.lua",
        &[
            &[
                "local Base = {}\n",
                "---@class Base\nlocal Base = {}\n",
                "local Base = { run = 1 }\n",
            ],
            &["Base.__index = Base\n"],
            &[
                "function Base.new(o) return setmetatable(o or {}, Base) end\n",
                "function Base:new() return self end\n",
            ],
            &[
                "function Base:run() return self.child end\n",
                "function Base.run() end\n",
                "Base.run = print\n",
            ],
            &[
                "Base.child = { deep = { er = 1 } }\n",
                "Base.child = nil\n",
                "Base.child = require('other')\n",
            ],
            &[
                "function helper() return Base end\n",
                "helper = nil\n",
                "local function helper() end\n",
            ],
            &[
                "return Base\n",
                "return Base.new()\n",
                "return { Base = Base }\n",
                "return require('other')\n",
            ],
        ],
    ),
    (
        "src/other.lua",
        &[
            &[
                "local base = require('base')\n",
                "local base = require('pack.base')\n",
                "---@type Base\nlocal base\n",
            ],
            &[
                "local Other = base.new({ mine = 1 })\n",
                "local Other = {}\n",
                "local Other = base\n",
            ],
            &[
                "function Other:run() self.more = 1 end\n",
                "function Other:extra() end\n",
            ],
            &[
                "base.child.deep.er = 2\n",
                "base.child.added = 2\n",
                "base.run = function() end\n",
            ],
            &["function helper() end\n", "shared = { base = base }\n"],
            &[
                "---@class Base\n---@field child Child\n",
                "---@class Child: Base\n---@field added string\n",
                "---@alias Child Base\n",
            ],
            &[
                "return Other\n",
                "return { new = base.new, mine = Other.mine }\n",
            ],
        ],
    ),
    (
        "lib/base.lua",
        &[&[
            "return { new = function() return { run = 1 } end }\n",
            "return function() end\n",
        ]],
    ),
    (
        "spec/base_spec.lua",
        &[&[
            "shared = {}\nhelper = print\nrequire('base').run = nil\n",
            "function shared.base() end\n",
        ]],
    ),
    (
        "main.lua",
        &[
            &["local base = require('base')\nlocal other = require('other')\n"],
            &["local one = base.new({})\none:run()\none.child.deep.er = one.child.added\n"],
            &["other:run()\nother.extra()\nother.new().mine = other.mine\n"],
            &["helper().child.deep = 1\nshared.base.run()\n"],
            &["---@param it Child\nlocal function f(it) it.added = it:run().child end\n"],
            &[
                "string.trim = 1\nlove.draw = 1\n",
                "x += 1\n",
                "goto done\n::done::\n",
            ],
        ],
    ),
    (
        "last.lua",
        &[
            &["love.draw()\nstring.trim()\nlove.other()\n"],
            &["love = {}\n"],
        ],
    ),
];

fn project() -> Texts {
    let files = PARTS.iter().map(|(path, parts)| {
        let text = parts.iter().map(|variants| variants[0]).collect::<String>();
        ((*path).to_owned(), text)
    });
    files.collect()
}

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&Lua, PARTS, 30);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    let mut texts = project();
    texts.retain(|path, _| path.ends_with(".lua"));
    check::moves(&Lua, &texts);
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&Lua, &project(), &[]);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Lua, &project(), 100);
    check::broken_states(&Lua, &project(), 300);
}

fn nested(before: &str, open: &str, inner: &str, close: &str, after: &str, depth: usize) -> Texts {
    let text = format!(
        "{before}{}{inner}{}{after}",
        open.repeat(depth),
        close.repeat(depth)
    );
    texts(&[("other.lua", OTHER), ("nested.lua", &text)])
}

/// Competing declarations expose accidental links after a depth cutoff.
const OTHER: &str = "\
---@class Point
---@field x Point
---@field y fun(): Point
function Point_y() end
local M = {}
function M.y() return M end
function M.id(it) return it end
return M
";

const START: &str = "\
local other = require('other')
local a = { y = other.id }
function a.id(it) return it end
function a.x() return a end
function a.w() return other end
";

#[test]
fn what_is_nested_too_deep_stays_open() {
    let check = |before: &str, open: &str, inner: &str, close: &str, after: &str| {
        let before = format!("{START}{before}");
        check::nesting(&Lua, |depth| {
            nested(&before, open, inner, close, after, depth)
        });
    };
    // Separate declarations by line so a misplaced link is observable.
    check("a.y(", "a.id(", "a", ").x()", ").x()\n");
    check("local b =\n", "(", "a", ".x())", "\nb.y()\nb.x()\n");
    check("local b =\na", ".x()", "", "", "\nb.x()\n");
    check(
        "local b =\n",
        "{ x =\n",
        "a",
        ", w =\na.x }",
        "\nb.w()\nb.y()\n",
    );
    check("local b =\n", "(a and ", "a", " or nil)", "\nb.x()\n");
    check(
        "local b =\na.x(",
        "function() a.x() return ",
        "a",
        " end",
        ")\nb.x()\n",
    );
    // Nested assignments can affect names outside the depth cutoff.
    check(
        "local b =\na\n",
        "do b.x() ",
        "b = other",
        " b.y() end",
        "\nb.x()\n",
    );
    check(
        "local b =\na\nlocal function f()\n",
        "if b.x() then ",
        "return other",
        " end",
        "\nreturn a\nend\nf().x()\nf().y()\n",
    );
    check(
        "",
        "while a.x() do ",
        "\nfunction Point_y() end\na.w = nil\n",
        " end",
        "\nPoint_y()\na.w()\n",
    );
    check(
        "",
        "local function f(\nb\n) b = a.x() ",
        "f(a).x()",
        " return b end",
        "\nf(a).x()\n",
    );
    check("---@type ", "(", "Point", ")[]", "\nlocal b\nb[1].x.y()\n");
    check(
        "---@type ",
        "{ w: Point, x: ",
        "Point",
        " }",
        "\nlocal b\nb.w.x.y()\n",
    );
    check(
        "---@type ",
        "fun(it: ",
        "Point",
        "): Point",
        "\nlocal b\nb().x.y()\n",
    );
}
