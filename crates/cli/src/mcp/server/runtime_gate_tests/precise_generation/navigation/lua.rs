//! Lua call resolution through local bindings, module exports, and `__call` metamethods.

use super::*;

#[test]
fn lua_cache_fields_are_not_references_to_a_same_named_local() {
    let path = "cache.lua";
    let source = "local function get(cache, make)
    if cache.result then return cache.result end
    local result = make()
    cache.result = result
    return result
end";
    with_indexed_files(&[(path, source)], |server| {
        let answers = navigation_answers(server, &json!({"path":path,"line":3,"column":11}));
        let refs = answers[2].1["matches"].as_array().expect("references");
        let uses: Vec<_> = refs
            .iter()
            .filter(|row| row["match_kind"] != "definition")
            .map(|row| (&row["line"], &row["column"]))
            .collect();
        assert_eq!(json!(uses), json!([[4, 20], [5, 12]]));
    });
}

#[test]
fn lua_calls_follow_the_selected_values_not_conditions_or_arguments() {
    let path = "src/pick.lua";
    let source = "local function short() end
local function long() end
local function choose(flag)
  local stored = flag and short or long
  return (flag and short or long)(short)
end
";
    with_indexed_files(&[(path, source)], |server| {
        let answers = |line, word| {
            navigation_answers(
                server,
                &json!({
                    "path": path, "line": line, "column": column_of(source, line, word),
                }),
            )
        };
        for (line, word) in [(1, "short"), (2, "long")] {
            let incoming = &answers(line, word)[4].1;
            let calls = incoming["matches"].as_array().expect("incoming calls");
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["call_line"], 5);
            assert_eq!(calls[0]["call_column"], column_of(source, 5, word));
        }
        let outgoing = &answers(3, "choose")[5].1;
        let calls = outgoing["matches"].as_array().expect("outgoing calls");
        let lines = calls
            .iter()
            .map(|row| row["line"].as_u64().expect("callee"));
        assert_eq!(lines.collect::<BTreeSet<_>>(), BTreeSet::from([1, 2]));
        assert_eq!(calls.len(), 2);
    });
}

#[test]
fn lua_callable_module_keeps_its_binding_and_dispatches_once() {
    let module = "local M = {}
function M.check_files(files) end
setmetatable(M, {__call = function(_, ...)
  return M.check_files(...)
end})
local mt = {}
function mt.__call() end
function M.class()
  local class = setmetatable({}, mt)
  return class
end
M.Stack = M.class()
return M
";
    let caller = "local check = require 'checker'
local function run()
  print(check)
  check.check_files({})
  check({})
  check 'file'
  check.Stack()
end
";
    let path = "src/checker/init.lua";
    let spec = "spec/checker_spec.lua";
    with_indexed_files(&[(path, module), (spec, caller)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let incoming = |file: &str, line, column| {
            runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(file.into()),
                    line: Some(line),
                    column: Some(column),
                    ..Default::default()
                })))
                .expect("incoming calls")
                .0
                .matches
        };
        let call = column_of(module, 3, "__call");
        for rows in [incoming(path, 3, call), incoming(spec, 1, 7)] {
            let sites = rows.iter().map(|row| (row.call_line, row.call_column));
            assert_eq!(
                sites.collect::<Vec<_>>(),
                [(Some(5), Some(3)), (Some(6), Some(3))]
            );
        }
        let binding = runtime
            .block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                path: Some(spec.into()),
                line: Some(5),
                column: Some(3),
                ..Default::default()
            })))
            .expect("local binding")
            .0;
        assert_eq!(binding.matches.len(), 1);
        assert_eq!(
            (binding.matches[0].path.as_str(), binding.matches[0].line),
            (spec, 1)
        );
        let uses = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some(path.into()),
                line: Some(3),
                column: Some(call),
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("lexical references")
            .0;
        assert!(uses.matches.is_empty());
        let direct = incoming(path, 2, column_of(module, 2, "check_files"));
        let mut sources = direct
            .iter()
            .map(|row| row.source_symbol.as_str())
            .collect::<Vec<_>>();
        sources.sort_unstable();
        assert_eq!(sources, ["__call", "run"]);
        let outgoing = runtime
            .block_on(server.outgoing_calls(Parameters(OutgoingCallsParams {
                path: Some(spec.into()),
                line: Some(2),
                column: Some(column_of(caller, 2, "run")),
                ..Default::default()
            })))
            .expect("outgoing calls")
            .0;
        let edges = outgoing
            .matches
            .iter()
            .map(|row| (row.path.as_str(), row.line, row.call_line));
        assert_eq!(
            edges.collect::<Vec<_>>(),
            [
                (path, 2, Some(4)),
                (path, 3, Some(5)),
                (path, 3, Some(6)),
                (path, 7, Some(7)),
            ]
        );
    });
}

#[test]
fn lua_indirect_exports_do_not_prove_a_function_has_no_callers() {
    let source = "local function run() end
local function unused() end
local function lookup() end
local plugin = class(require 'base')
function plugin:init()
  self:register('start', run, unused)
  self.handlers.start()
end
local internal = { unused = unused }
return { resolve = lookup }
";
    let base =
        "local M = {}\nfunction M:register(key, f, other) self.handlers[key] = f end\nreturn M";
    let large = "-".repeat(crate::settings::DEFAULT_MAX_FILE_BYTES + 1);
    let files = [
        ("main.lua", source),
        ("base.lua", base),
        ("use.lua", "require('main').resolve()"),
        ("large.lua", large.as_str()),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, complete) in [(1, false), (2, true), (3, false)] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some("main.lua".into()),
                    line: Some(line),
                    column: Some(16),
                    ..Default::default()
                })))
                .expect("local function callers")
                .0;
            assert!(calls.matches.is_empty());
            assert_eq!(calls.completeness.complete, complete);
        }
    });
}

#[test]
fn lua_reexported_calls_are_candidates_when_a_global_writer_may_be_missing() {
    // An oversized source leaves open the possibility of another assignment to `Tools`.
    let ignored = "-".repeat(crate::settings::DEFAULT_MAX_FILE_BYTES + 1);
    let callable = "local M = {}\nsetmetatable(M, { __call = function() end })\nreturn M";
    let files = [
        ("large.lua", ignored.as_str()),
        ("task.lua", callable),
        ("other.lua", callable),
        (
            "tools.lua",
            "local M = {}\nM.run = require 'task'\nreturn M",
        ),
        (
            "setup.lua",
            "App = {}\nApp.tools = require 'tools'\nTools = App.tools",
        ),
        ("main.lua", "print(Tools.run)\nTools.run()\n-- Tools.run()"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let column = Some(column_of(callable, 2, "__call"));
        for path in ["task.lua", "other.lua"] {
            let calls = runtime
                .block_on(server.incoming_calls(Parameters(IncomingCallsParams {
                    path: Some(path.into()),
                    line: Some(2),
                    column,
                    ..Default::default()
                })))
                .expect("possible calls")
                .0;
            assert!(!calls.completeness.complete);
            if path == "task.lua" {
                assert_eq!(calls.matches.len(), 1);
                let call = &calls.matches[0];
                assert_eq!(call.call_line, Some(2));
                assert_eq!(call.precision.as_deref(), Some("heuristic"));
            } else {
                assert!(calls.matches.is_empty());
            }
        }
        let refs = runtime
            .block_on(server.find_references(Parameters(FindReferencesParams {
                path: Some("task.lua".into()),
                line: Some(2),
                column,
                include_definition: Some(false),
                ..Default::default()
            })))
            .expect("written references")
            .0;
        assert!(refs.matches.is_empty());
    });
}
