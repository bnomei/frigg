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
3: =main.lua/changed().diagnostic. @class/Document#diagnostic.
4: main.lua/changed().diagnostic.
5: main.lua/changed().diagnostic.
6: @class/Document#diagnostic. main.lua/changed().diagnostic.
8: main.lua/changed().diagnostic. @class/Diagnostic.File#refreshAfter()."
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
13: =main.lua/refreshWorkspace()._().diagnostic. @class/Document#diagnostic.
14: main.lua/refreshWorkspace()._().diagnostic.
15: main.lua/refreshWorkspace()._().diagnostic.
16: @class/Document#diagnostic. main.lua/refreshWorkspace()._().diagnostic.
18: main.lua/refreshWorkspace()._().diagnostic. @class/Feature.Diagnostic.File#isCurrent()."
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
6: =main.lua/diagnose().converter. @class/Document#converter.
7: @class/Diagnostic.Param#
8: @class/Diagnostic.Param#converter. main.lua/diagnose().converter.
9: @class/Diagnostic.Param#converter.
10: @class/Diagnostic.Param# @class/Document#
11: =main.lua/diagnose().either#converter. main.lua/diagnose().converter.
12: @class/Diagnostic.Param#
13: @class/Document#converter. @class/Document#converter.
14: @class/Document#converter. main.lua/diagnose().converter."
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
    let document = &run.documents["parser/init.lua"];
    let field = document
        .occurrences
        .iter()
        .find(|o| o.is_definition && o.place.start_line + 1 == 6)
        .expect("jit field");
    let symbol = &document.symbols[field.symbol as usize];
    let mut references = Vec::new();
    for (path, document) in &run.documents {
        for o in &document.occurrences {
            if !o.is_definition && &document.symbols[o.symbol as usize] == symbol {
                references.push((
                    path.as_str(),
                    o.place.start_line + 1,
                    o.place.start_column + 1,
                ));
            }
        }
    }
    assert_eq!(
        references,
        [("main.lua", 5, 9), ("parser/init.lua", 12, 15)]
    );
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
fn indexed_initializers_need_an_unambiguous_element_annotation() {
    let types = "\
---@alias Hint { offset: integer }
---@alias Other { text: string }
---@alias Either Hint|Other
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
";
    let run = resolve(&[("types.lua", types), ("main.lua", main)]);
    let document = &run.documents["main.lua"];
    // Each literal must still declare its own key, not borrow another's identity.
    let offsets = document.declarations.iter().filter(|d| d.name == "offset");
    assert_eq!(offsets.count(), 8, "{document}");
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
