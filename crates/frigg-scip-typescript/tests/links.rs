//! Inline expectations for TypeScript links. `// run = Base#run().` checks the first `run`
//! on that line. ` & ` joins targets, `?` means open, `-` means outside the project and
//! `nothing` expects no occurrence. Zero-width markers such as callback candidates
//! do not count as links.

use std::collections::BTreeSet;

use frigg_scip::check::{self, Run, Texts};
use frigg_scip::{Guess, Language, OPEN_PREFIX, OUTSIDE_PREFIX};
use frigg_scip_typescript::TypeScript;

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    files
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect()
}

/// Normalize symbols by removing shared prefixes and file paths.
fn said(run: &Run, path: &str, line: usize, column: usize) -> BTreeSet<String> {
    let document = &run.documents[path];
    let here = document.occurrences.iter().filter(|one| {
        let place = one.place;
        (place.start_line, place.start_column) == (line as u32, column as u32)
            && place.start_column != place.end_column
    });
    here.map(|one| {
        let symbol = &document.symbols[one.symbol as usize];
        match symbol.split_once(" . . ") {
            Some((_, name)) => name
                .rsplit_once("`/")
                .map_or(name, |(_, name)| name)
                .to_owned(),
            None if symbol.starts_with(OPEN_PREFIX) => "?".to_owned(),
            None if symbol.starts_with(OUTSIDE_PREFIX) => "-".to_owned(),
            None => symbol.clone(),
        }
    })
    .collect()
}

fn links(files: &[(&str, &str)]) {
    let texts = texts(files);
    let run = check::run(&TypeScript, &texts, None);
    assert_eq!(run.summary.unfinished, 0);
    let mut checked = 0;
    for (path, text) in &texts {
        for (number, line) in text.lines().enumerate() {
            let Some((code, expected)) = line.split_once(" // ") else {
                continue;
            };
            for (name, expected) in expected.split(", ").filter_map(|one| one.split_once(" = ")) {
                let is_part = |sign: Option<char>| sign.is_some_and(char::is_alphanumeric);
                let column = code.match_indices(name).map(|(at, _)| at).find(|at| {
                    !is_part(code[..*at].chars().next_back())
                        && !is_part(code[at + name.len()..].chars().next())
                });
                assert!(column.is_some(), "no {name} in {code}");
                let column = column.unwrap_or_default();
                let expected = expected.split(" & ").filter(|one| *one != "nothing");
                let expected = expected.map(str::to_owned).collect();
                let said = said(&run, path, number, column);
                assert_eq!(said, expected, "{name} in {path}: {code}");
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "nothing was checked");
}

const LIB: (&str, &str) = (
    "src/lib.ts",
    "\
export interface Item { id: number; next: Item }
export interface Shape { area(): number }
export class Base implements Shape { item!: Item; area() { return 1 } static of() { return new Base() } }
export function wrap<T>(value: T): { value: T } { return { value } }
export const list: Item[] = [];
export default Base;
",
);

#[test]
fn modules_are_found_like_the_settings_say() {
    links(&[
        LIB,
        (
            "src/index.ts",
            "export * from './lib';\nexport { wrap as pack } from './lib';\nexport * as all from './lib';\n",
        ),
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "paths": { "~/*": ["./src/*"] } } } // comment"#,
        ),
        (
            "package.json",
            r#"{ "name": "root", "workspaces": ["packages/*"] }"#,
        ),
        (
            "packages/acme/package.json",
            r#"{ "name": "@acme/core", "exports": { ".": "./src/main.ts", "./x/*": { "types": "./dist/more/*.d.ts" } } }"#,
        ),
        (
            "packages/acme/tsconfig.json",
            r#"{ "compilerOptions": { "rootDir": "src", "outDir": "dist" } }"#,
        ),
        (
            "packages/acme/src/main.ts",
            "export const main = { deep: 1 };\n",
        ),
        (
            "packages/acme/src/more/one.ts",
            "export const one = { deep: 1 };\n",
        ),
        (
            "packages/app/package.json",
            r#"{ "name": "app", "dependencies": { "@acme/core": "workspace:*" } }"#,
        ),
        (
            "packages/app/a.ts",
            "\
import { main } from '@acme/core'; // main = main.
import { one } from '@acme/core/x/one'; // one = one.
main.deep; one.deep; // main = main., deep = main.deep.
",
        ),
        (
            "app/a.ts",
            "\
import { list, pack, all } from '../src/index.js'; // list = list., pack = wrap().
import Start, { Base } from '~/lib'; // Base = Base#
import { nothing } from './missing'; // nothing = ?
import { from } from 'installed'; // from = -
list[0].next.id; // next = Item#next., id = Item#id.
all.Base.of().item; // Base = Base#, of = Base#of()., item = Base#item.
new Start().item; // item = Base#item.
nothing.id; nothing.unheard; // nothing = ?, id = ?, unheard = ?
from.id; // from = -, id = -
",
        ),
    ]);
}

#[test]
fn a_leading_slash_needs_a_matching_path_mapping() {
    let input = "frontend/src/input.ts";
    let source = "import { toggle } from '/src/store';\ntoggle();";
    let mut files = texts(&[
        ("src/store.ts", "export function toggle() {}"),
        ("frontend/package.json", r#"{"name":"frontend"}"#),
        (
            "frontend/src/store.ts",
            "function web() {} export { web as toggle };",
        ),
        (
            "other/src/store.ts",
            "function other() {} export { other as toggle };",
        ),
        (
            "other/tsconfig.json",
            r#"{"compilerOptions":{"paths":{"/*":["./*"]}}}"#,
        ),
        ("other/src/input.ts", source),
        (input, source),
    ]);
    let mut last = None;
    for (settings, target) in [
        ("{}", "?"),
        (r#"{"paths":{"/*":["./*"]}}"#, "web()."),
        (
            r#"{"paths":{"/*":["./*"],"/src/store":["../other/src/store"]}}"#,
            "other().",
        ),
        (r#"{"baseUrl":".","paths":{"@/*":["./*"]}}"#, "?"),
        (r#"{"paths":{"*":["./*"]}}"#, "web()."),
        (r#"{"baseUrl":".","paths":{"*":["*"]}}"#, "?"),
        (r#"{"baseUrl":"/host","paths":{"/*":["./*"]}}"#, "?"),
        (r#"{"paths":{"/*":["../../*","./*"]}}"#, "?"),
        (r#"{"paths":{"/*":["./missing/*","./*"]}}"#, "web()."),
        (r#"{"paths":{"/src/*":["./lib/*"]}}"#, "?"),
    ] {
        files.insert(
            "frontend/tsconfig.json".into(),
            format!(r#"{{"compilerOptions":{settings}}}"#),
        );
        let run = check::run(&TypeScript, &files, last.as_ref());
        let expected = BTreeSet::from([target.to_owned()]);
        assert_eq!(said(&run, input, 0, 9), expected, "import with {settings}");
        assert_eq!(said(&run, input, 1, 0), expected, "call with {settings}");
        assert_eq!(
            said(&run, "other/src/input.ts", 1, 0),
            BTreeSet::from(["other().".to_owned()])
        );
        last = Some(run);
    }
}

#[test]
fn conditions_and_settings_of_an_import_count() {
    let one = "export const which = { x: 1 };\n";
    let bundler = r#"{ "compilerOptions": { "module": "esnext", "moduleResolution": "bundler" } }"#;
    let node = r#"{ "compilerOptions": { "module": "nodenext" } }"#;
    let suffixes = r#"{ "compilerOptions": { "moduleSuffixes": [".ios", ""] } }"#;
    let manifest = r##"{
        "name": "self", "type": "module",
        "imports": { "#own": { "node": "./one.ts", "default": "./two.ts" } },
        "exports": { ".": { "require": "./one.ts", "import": "./two.ts" } }
    }"##;
    links(&[
        // Only bundlers leave `node` and `require` out.
        ("a/tsconfig.json", bundler),
        ("a/package.json", manifest),
        ("a/one.ts", one),
        ("a/two.ts", "export const which = { y: 1 };\n"),
        (
            "a/use.ts",
            "\
import { which as own } from '#own';
import { which } from 'self';
own.y; which.y; // y = which.y.
which.y; // which = which., y = which.y.
",
        ),
        // Node export conditions depend on the importing file's module format.
        ("b/tsconfig.json", node),
        ("b/package.json", manifest),
        ("b/one.ts", one),
        ("b/two.ts", one),
        (
            "b/use.ts",
            "import { which } from 'self'; // which = ?\nwhich.x; // x = ?\n",
        ),
        // A platform suffix can take precedence over the unsuffixed file.
        ("c/tsconfig.json", suffixes),
        ("c/one.ts", one),
        ("c/one.ios.ts", one),
        ("c/two.ts", one),
        (
            "c/use.ts",
            "\
import { which } from './one'; // which = ?
import { which as other } from './two'; // which = which.
",
        ),
        // The unindexed second base could override the first base's `paths`.
        (
            "d/tsconfig.json",
            r#"{ "extends": ["./tsconfig.base.json", "./strict.json"] }"#,
        ),
        (
            "d/tsconfig.base.json",
            r#"{ "compilerOptions": { "paths": { "lib": ["./one.ts"] } } }"#,
        ),
        (
            "d/strict.json",
            r#"{ "compilerOptions": { "paths": { "lib": ["./two.ts"] } } }"#,
        ),
        ("d/one.ts", one),
        ("d/two.ts", one),
        ("d/use.ts", "import { which } from 'lib'; // which = ?\n"),
        // An unavailable package base may override both paths and export conditions.
        (
            "e/tsconfig.json",
            r#"{ "extends": ["../d/tsconfig.base.json", "settings/tsconfig.json"] }"#,
        ),
        ("e/use.ts", "import { which } from 'lib'; // which = ?\n"),
        (
            "f/tsconfig.json",
            r#"{
                "extends": "expo/tsconfig.base",
                "compilerOptions": { "module": "preserve", "moduleResolution": "bundler" }
            }"#,
        ),
        (
            "f/package.json",
            r#"{ "name": "phone", "exports": {
                ".": { "react-native": "./one.ts", "default": "./two.ts" },
                "./same": { "types": "./two.ts", "react-native": "./one.ts" }
            } }"#,
        ),
        ("f/one.ts", one),
        ("f/two.ts", one),
        (
            "f/use.ts",
            "\
import { which } from 'phone'; // which = ?
import { which as same } from 'phone/same'; // which = which.
",
        ),
    ]);
}

#[test]
fn members_are_found_through_types_that_nobody_wrote() {
    links(&[
        LIB,
        ("a.ts", "\
import { Base, Item, list, wrap } from './src/lib';
const wrapped = wrap(Base.of());
wrapped.value.item.id; // value = wrap().value., item = Base#item., id = Item#id.
list.map(one => one.next).filter(Boolean)[0].id; // next = Item#next., id = Item#id.
list.map(({ next: { id } }) => id); // next = Item#next.
const [first, ...others] = list;
first.id; others.pop()!.next; // id = Item#id., next = Item#next.
export async function load() { return { base: new Base() } }
load().then(all => all.base.area()); // base = load().base., area = Base#area().
async function run() { for await (const one of [load()]) one.base.item; } // base = load().base., item = Base#item.
class Own extends Base { get far() { return this.item.next } } // item = Base#item., next = Item#next.
new Own().far.id; // far = Own#far., id = Item#id.
type Named = { [K in 'one' | 'two']: Item };
declare const named: Named & Partial<Base>;
named.one.id; named.item?.next; // id = Item#id., item = Base#item., next = Item#next.
type Result<F> = F extends (...all: any[]) => Promise<infer R> ? R : never;
declare const result: Result<typeof load>;
result.base.item; // base = load().base., item = Base#item.
const item: Item = { id: 1, next: null! }; // id = Item#id., next = Item#next.
interface Loose { [key: string]: any } interface Late extends Loose, Item { own: 1 }
declare const late: Late;
late.id; late.own; late.other; // id = Item#id., own = Late#own., other = -
const byName = new Map<string, Item>();
byName.values().next().value?.id; // id = Item#id.
type Without<T = unknown> = keyof T extends never ? Item : Base;
declare const without: Without, not: Without<Item>;
without.next; not.item; // next = Item#next., item = Base#item.
"),
    ]);
}

#[test]
fn members_belong_to_the_object_that_they_are_used_on() {
    links(&[
        ("a.ts", "\
class One { x = 1; self(): this { return this } }
class Two extends One { x = 2; go() { super.self().x } } // self = One#self()., x = Two#x.
const opts = new One();
export function body(first = opts.x) { // opts = opts., x = One#x.
  var opts = new Two();
  return opts.x; // x = Two#x.
}
declare function one(): Promise<One>;
declare function two(): Promise<Two>;
export async function all(both: Readonly<[One, Two]>) {
  const [a, b] = await Promise.all([one(), two()]);
  a.x; // x = One#x.
  b.x; // x = Two#x.
  const [c, d] = both;
  c.x; // x = One#x.
  d.x; // x = Two#x.
}
interface Add { type: 'add'; payload: { n: 1 } }
interface Remove { type: 'remove'; payload: { n: 2 } }
declare function dispatch(action: Add | Remove): void;
dispatch({ type: 'add', payload: { n: 1 } }); // type = Add#type., payload = Add#payload., n = Add#payload.n.
"),
        // Assigning `Menu.Item` does not provide a declared JSX member target.
        ("menu.tsx", "export function Item() { return <a /> }\nexport function Menu() { return <a /> }\nMenu.Item = Item;\n"),
        ("b.tsx", "import { Menu } from './menu';\nexport const one = <Menu.Item />; // Menu = Menu()., Item = ?\n"),
    ]);
}

#[test]
fn assigned_functions_require_the_original_receiver_and_one_unconditional_write() {
    links(&[
        (
            "factory.ts",
            "\
function make() { return 1 }
make.run(); // run = ?
make.run = function <T>(x: T) { return x }; // make = make()., run = make().run().
make.extra = () => 1; // extra = make().extra().
make.run(1); // run = make().run().
export default make;
export const other = () => 2;
other.run = () => 3; // run = other.run().
",
        ),
        (
            "use.ts",
            "\
import build, { other as second } from './factory';
build.run('x'); // build = make()., run = make().run().
build(); // build = make().
build.extra(); // extra = make().extra().
second.run(); // run = other.run().
function shadow(build: typeof second) { build.run() } // run = ?
",
        ),
        (
            "changed.ts",
            "\
import first from './factory';
import same from './factory';
if (flag) same.run = () => 2; // run = ?
first.run(); // run = ?
",
        ),
        (
            "alias.ts",
            "\
import first from './factory';
const alias = first;
alias.run(); // run = ?
alias.run = () => 2;
first.run(); // run = ?
",
        ),
        (
            "unsafe.ts",
            "\
export function replaced() {}
replaced.run = () => 1; // run = ?
replaced.run = () => 2; // run = ?
replaced.run(); // run = ?
export function conditional() {}
if (flag) conditional.run = () => 1;
conditional.run(); // run = ?
export function nested() {}
nested.run = () => 1;
function change() { nested.run = () => 2; }
nested.run(); // run = ?
export function indexed() {}
indexed.run = () => 1;
indexed[key] = () => 2;
indexed.run(); // run = ?
export function escaped() {}
escaped.run = () => 1;
const alias = escaped; alias.run = () => 2;
escaped.run(); // run = ?
export function changed() {}
changed.run = () => 1;
changed = () => 2;
changed.run(); // run = ?
export function indirect() {}
indirect.run = () => 1;
indirect.run = replacement;
indirect.run(); // run = ?
let saved;
export const shared = saved = () => 1;
shared.run = () => 1;
saved.run = () => 2;
shared.run(); // run = ?
export function chained() {}
chained.run = saved = () => 1;
chained.run(); // run = ?
",
        ),
    ]);
}

#[test]
fn overwriting_an_assigned_function_invalidates_imported_callers() {
    let mut files = texts(&[
        (
            "factory.ts",
            "export function make() {}\nmake.run = () => 1;\n",
        ),
        ("use.ts", "import { make } from './factory';\nmake.run();\n"),
    ]);
    let first = check::run(&TypeScript, &files, None);
    assert_eq!(
        said(&first, "use.ts", 1, 5),
        BTreeSet::from(["make().run().".into()])
    );
    files
        .get_mut("factory.ts")
        .expect("factory")
        .push_str("delete make.run;\n");
    let changed = check::run(&TypeScript, &files, Some(&first));
    assert_eq!(changed.summary.unfinished, 0);
    assert_eq!(said(&changed, "use.ts", 1, 5), BTreeSet::from(["?".into()]));
}

#[test]
fn calls_through_a_local_alias_keep_both_the_binding_and_the_imported_function() {
    let path = "link.ts";
    let mut files = texts(&[
        (
            "renderer.ts",
            "export function relative() { return '.'; }\n",
        ),
        (
            path,
            "\
import { relative } from './renderer';
interface Path { relative(): string }
declare const path: Path;
export function link() {
  let relativePath = relative;
  void relativePath;
  {
    `${relativePath()} ${relativePath()}`;
    let relative = path.relative();
    relative += '/';
  }
}
",
        ),
    ]);
    let first = check::run(&TypeScript, &files, None);
    assert_eq!(first.summary.unfinished, 0);
    let local = BTreeSet::from(["local 0".into()]);
    assert_eq!(said(&first, path, 4, 6), local);
    assert_eq!(
        said(&first, path, 4, 21),
        BTreeSet::from(["relative().".into()])
    );
    assert_eq!(said(&first, path, 5, 7), local);
    for column in [7, 25] {
        assert_eq!(
            said(&first, path, 7, column),
            BTreeSet::from(["local 0".into(), "relative().".into()])
        );
    }
    assert_eq!(
        said(&first, path, 8, 24),
        BTreeSet::from(["Path#relative().".into()])
    );
    assert_eq!(said(&first, path, 9, 4), BTreeSet::from(["local 1".into()]));

    files
        .get_mut("renderer.ts")
        .expect("renderer")
        .push_str("relative = () => '/';\n");
    let changed = check::run(&TypeScript, &files, Some(&first));
    assert_eq!(changed.summary.unfinished, 0);
    for column in [7, 25] {
        assert_eq!(said(&changed, path, 7, column), local);
    }
}

#[test]
fn calls_through_a_factory_result_keep_the_alias_and_only_the_returned_function() {
    links(&[
        (
            "factory.ts",
            "\
export function createConverter() {
  function convert() { return 1; } // convert = createConverter().convert().
  return convert; // convert = createConverter().convert().
}
export function other(): () => number { function convert() { return 2; } return convert; }
export function choose(flag: boolean) {
  function convert() {}
  function rival() {}
  if (flag) return rival;
  return convert;
}
export function maybe(flag: boolean) { function convert() {} if (flag) return convert; }
export function changed() { function convert() {} convert = () => {}; return convert; }
export function replaced() { function convert() {} return convert; }
replaced = () => () => {};
",
        ),
        (
            "caller.ts",
            "\
import { createConverter as make, other, choose, maybe, changed, replaced } from './factory';
export function run() {
  let convert = make(); // convert = local 0, make = createConverter().
  void convert; // convert = local 0
  [1].forEach(() => convert()); // convert = local 0 & createConverter().convert().
  [2].forEach(() => convert()); // convert = local 0 & createConverter().convert().
  {
    const convert = other();
    convert(); // convert = local 1 & other().convert().
  }
  let reset = make();
  reset = () => 3;
  reset(); // reset = local 2
  const uncertain = choose(true);
  uncertain(); // uncertain = local 3
  const overwritten = changed();
  overwritten(); // overwritten = local 4
  const swapped = replaced();
  swapped(); // swapped = local 5
  const optional = maybe(true);
  optional(); // optional = local 6
  const renamed = make();
  renamed(); // renamed = local 7 & createConverter().convert().
}
",
        ),
    ]);
}

#[test]
fn a_returned_named_function_expression_escapes_without_claiming_the_alias_call() {
    let path = "incremental.ts";
    let factory = "\
export function createIncrementalBuild(ok: boolean) {
  if (!ok) return null;
  return function build(n: number) { return n; };
}
const other = function build() {};
";
    let caller = "\
import { createIncrementalBuild } from './incremental';
export function compile(enabled: boolean) {
  let incremental = enabled ? createIncrementalBuild(enabled) : null;
  return {
    build(n: number) {
      if (incremental) n++;
      if (incremental) {
        const result = incremental(n);
        incremental = null;
        return result;
      }
      return n;
    }
  };
}
compile(true).build(1);
";
    let files = texts(&[(path, factory), ("index.ts", caller)]);
    let run = check::run(&TypeScript, &files, None);
    assert_eq!(run.summary.unfinished, 0);
    let origin = said(&run, path, 2, 18);
    let symbol = origin.first().expect("returned function expression");
    assert!(symbol.starts_with("local "));
    let marker = frigg_scip::escape_symbol(TypeScript::NAME, &format!("local {path}:{symbol}"));
    let open = run.documents.values().flat_map(|doc| {
        doc.occurrences.iter().filter_map(move |o| {
            let s = &doc.symbols[o.symbol as usize];
            let p = o.place;
            s.starts_with(OPEN_PREFIX).then_some((
                doc.path.as_str(),
                p.start_line,
                p.start_column,
                p.end_column,
                s,
            ))
        })
    });
    assert_eq!(open.collect::<Vec<_>>(), [(path, 2, 18, 18, &marker)]);

    let alias = said(&run, "index.ts", 2, 6);
    assert_eq!(alias.len(), 1);
    assert!(alias.first().is_some_and(|s| s.starts_with("local ")));
    for (line, column) in [(5, 10), (6, 10), (7, 23), (8, 8)] {
        assert_eq!(said(&run, "index.ts", line, column), alias);
    }
    let public = BTreeSet::from(["compile().build().".into()]);
    assert_eq!(said(&run, "index.ts", 4, 4), public);
    assert_eq!(said(&run, "index.ts", 15, 14), public);
}

#[test]
fn storing_a_factory_result_marks_only_the_escaped_callback_not_the_readers() {
    let path = "cache.ts";
    let source = "\
const key = Symbol();
type Cache = { [key]: () => number };
export function prepare(store: Cache) {
  store[key] ??= createCache();
}
function createCache(): Cache[typeof key] {
  return createConverter();
  function createConverter() {
    function convert() { return 1; }
    return convert;
  }
}
function first(store: Cache) {
  let convert = store[key];
  convert(); convert();
}
function second(store: Cache) {
  let convert = store[key];
  convert(); convert();
}
";
    let run = check::run(&TypeScript, &texts(&[(path, source)]), None);
    assert_eq!(run.summary.unfinished, 0);
    let doc = &run.documents[path];
    let origin = said(&run, path, 8, 13);
    let symbol = origin.first().expect("returned function");
    assert!(symbol.starts_with("local "));
    let marker = frigg_scip::escape_symbol(TypeScript::NAME, &format!("local {path}:{symbol}"));
    let open = doc.occurrences.iter().filter_map(|o| {
        let s = &doc.symbols[o.symbol as usize];
        let p = o.place;
        s.starts_with(OPEN_PREFIX)
            .then_some((p.start_line, p.start_column, p.end_column, s))
    });
    assert_eq!(open.collect::<Vec<_>>(), [(3, 17, 17, &marker)]);
    assert_eq!(
        said(&run, path, 3, 17),
        BTreeSet::from(["createCache().".into()])
    );
    assert_eq!(said(&run, path, 6, 9), said(&run, path, 7, 11));
    assert_eq!(said(&run, path, 9, 11), origin);
    assert_ne!(said(&run, path, 13, 6), said(&run, path, 17, 6));
    for line in [13, 17] {
        let alias = said(&run, path, line, 6);
        assert_ne!(alias, origin);
        for column in [2, 13] {
            assert_eq!(said(&run, path, line + 1, column), alias);
        }
    }
}

#[test]
fn stored_callbacks_require_a_stable_origin_and_a_property_write() {
    let path = "control.ts";
    let source = "\
export function make() { function convert() {} return convert; }
function cache(flag: boolean) {
  if (flag) return () => {};
  return nested();
  function nested() { function convert() {} return convert; }
}
function changed() { function convert() {} convert = () => {}; return convert; }
function prepare(store: any) {
  const alias = make();
  alias();
  store.key = cache(true);
  store.key ??= changed();
  store.key += make();
}
function shadow(store: any, make: typeof changed) { store.key ??= make(); }
";
    let run = check::run(&TypeScript, &texts(&[(path, source)]), None);
    assert_eq!(run.summary.unfinished, 0);
    let doc = &run.documents[path];
    assert!(
        !doc.occurrences
            .iter()
            .any(|o| !o.is_definition && o.place.start_column == o.place.end_column)
    );
    let mut direct = said(&run, path, 8, 8);
    direct.insert("make().convert().".into());
    assert_eq!(said(&run, path, 9, 2), direct);

    // A plain assignment instead of arithmetic stores the returned function.
    let source = source.replace("store.key += make()", "store.key = make()");
    let edited = check::run(&TypeScript, &texts(&[(path, &source)]), Some(&run));
    assert_eq!(edited.summary.unfinished, 0);
    let doc = &edited.documents[path];
    let callback = doc
        .symbols
        .iter()
        .find(|s| s.ends_with("/make().convert()."))
        .expect("project callback");
    let marker = frigg_scip::escape_symbol(TypeScript::NAME, callback);
    let sites = doc.occurrences.iter().filter_map(|o| {
        let p = o.place;
        (doc.symbols[o.symbol as usize] == marker).then_some((
            p.start_line,
            p.start_column,
            p.end_column,
        ))
    });
    assert_eq!(sites.collect::<Vec<_>>(), [(12, 14, 14)]);
    assert_eq!(said(&edited, path, 9, 2), direct);
}

#[test]
fn alias_calls_do_not_follow_writes_shadowed_names_or_matching_signatures() {
    links(&[
        (
            "renderer.ts",
            "export function relative() { return '.'; }\n",
        ),
        (
            "use.ts",
            "\
import { relative, relative as render } from './renderer';
export function run() {
  const alias = render;
  alias(); // alias = local 0 & relative().
  {
    const alias = () => '/';
    alias(); // alias = local 1
  }
  let changed = relative;
  changed = () => '/';
  changed(); // changed = local 2
  function reset() { captured = () => '/'; }
  let captured = relative;
  reset();
  captured(); // captured = local 4
  const choice = Math.random() ? relative : alias;
  choice(); // choice = local 5
}
export function shadow(relative: typeof render) {
  let copy = relative;
  copy(); // copy = local 7
}
export function dynamic() {
  let indirect = relative;
  eval('indirect = other');
  indirect(); // indirect = local 8
}
",
        ),
    ]);
}

#[test]
fn conditions_say_which_type_is_left() {
    links(&[(
        "a.ts",
        "\
interface One { kind: 'one'; of: { x: 1 } }
interface Two { kind: 'two'; of: { x: 2 } }
class Three { of = { x: 3 } }
declare function isOne(it: unknown): it is One;
export function f(it: One | Two, other: Two | Three | string) {
  it.of; // of = One#of. & Two#of.
  if (it.kind === 'one') it.of; else // of = One#of.
    it.of; // of = Two#of.
  switch (it.kind) {
    case 'two': it.of; break; // of = Two#of.
    default: it.of; // of = One#of.
  }
  switch (true) {
    case isOne(it): it.of; break; // of = One#of.
    default: it.of; // of = Two#of.
  }
  if (typeof other === 'string') return;
  if (other instanceof Three) return other.of; // of = Three#of.
  other.of; // of = Two#of.
  if (isOne(it)) return;
  [1].map(() => it.of); // of = Two#of.
  function early() { return it.of } // of = One#of. & Two#of.
  class Early { field = 1; method() { return it.of } } // of = One#of. & Two#of.
  it.of; // of = Two#of.
}
export function named(it: One | Two, other: One | Two) {
  const is = it.kind === 'one', not = !is;
  if (is) it.of; // of = One#of.
  if (not) it.of; // of = Two#of.
  let later = it.kind === 'one';
  if (later) it.of; // of = One#of. & Two#of.
  const changed = other.kind === 'one';
  if (changed) other.of; // of = One#of. & Two#of.
  other = it;
}
",
    )]);
}

#[test]
fn a_test_keeps_the_stricter_type() {
    links(&[(
        "a.ts",
        "\
class One { constructor(public value: number) {} }
class Two { constructor(public value: string) {} }
class Three { constructor(public value: number) {} }
export function classes(it: One | Two | Three) {
  if (it instanceof One) return it.value; // value = One#value.
  if (it instanceof Two) return it.value; // value = Two#value.
  return it.value; // value = Three#value.
}
interface Draft { id?: string }
interface Saved extends Draft { id: string }
interface Named { id?: string; name?: string }
declare function isSaved(it: Draft): it is Saved;
declare function isNamed(it: any): it is Named;
export function drafts(it: Draft, other: Named) {
  if (isSaved(it)) it.id; // id = Saved#id.
  if (isNamed(it)) it.id; else // id = Named#id.
    it.id; // id = Draft#id.
  if (isNamed(other)) other.id; // id = Named#id.
}
interface P { kind: 'p'; of: 1 }
interface Q { kind: 'q'; of: 2 }
type Both = P | Q;
type Same<T> = { [K in keyof T]: T[K] };
export function unions(a: Both | One, b: { id: 1 } & (P | Q), c: Same<P | Q>) {
  if ('kind' in a && a.kind === 'p') a.of; // of = P#of.
  if (b.kind === 'p') b.of; else // of = P#of.
    b.of; // of = Q#of.
  if (c.kind === 'q') c.of; // of = Q#of.
}
declare function isRecord(it: unknown): it is Record<string, any>;
export function records(it: string | P) {
  if (isRecord(it)) it.of; // of = P#of.
}
",
    )]);
}

#[test]
fn a_labeled_loop_links_only_its_named_break_through_a_switch() {
    let path = "plugins.ts";
    let source = "\
export function findStaticPlugins() {
  let lastProperty = 1;
  arrayLoop: for (let j = 0; j < 4; j++) {
    switch (j) {
      case 0:
        if (j !== lastProperty) break arrayLoop;
        break;
    }
  }
}
findStaticPlugins();
";
    let run = check::run(&TypeScript, &texts(&[(path, source)]), None);
    assert_eq!(run.summary.unfinished, 0);
    let doc = &run.documents[path];
    let label = doc
        .declarations
        .iter()
        .find(|d| d.name == "arrayLoop")
        .expect("label");
    assert_eq!(label.kind, frigg_scip::SymbolKind::Label);
    assert!(doc.symbols[label.symbol as usize].starts_with("local "));
    let places = doc
        .occurrences
        .iter()
        .filter(|o| o.symbol == label.symbol)
        .map(|o| {
            let p = o.place;
            (p.start_line, p.start_column, p.end_column, o.is_definition)
        });
    assert_eq!(
        places.collect::<Vec<_>>(),
        [(2, 2, 11, true), (5, 38, 47, false)]
    );
    assert_eq!(said(&run, path, 5, 12), BTreeSet::from(["local 2".into()]));
    assert_eq!(said(&run, path, 5, 18), BTreeSet::from(["local 0".into()]));
    assert_eq!(
        said(&run, path, 10, 0),
        BTreeSet::from(["findStaticPlugins().".into()])
    );
}

#[test]
fn labels_are_separate_from_values_and_do_not_escape_their_statements_or_functions() {
    links(&[(
        "labels.ts",
        "\
export function run() {
  const retry = () => true; // retry = local 0
  retry: inner: while (true) { // retry = local 1, inner = local 2
    if (retry()) { // retry = local 0
      continue retry; // retry = local 1
    }
    if (retry()) continue inner; // inner = local 2
    function nested() { break retry; } // retry = ?
    (() => { continue retry; })(); // retry = ?
    break retry; // retry = local 1
  }
  retry: { // retry = local 4
    class Example { static { break retry; } } // retry = ?
    while (true) { continue retry; } // retry = ?
    break retry; // retry = local 4
  }
  retry(); // retry = local 0
  break retry; // retry = ?
}
",
    )]);
}

#[test]
fn what_leads_out_of_a_statement_stays_true_behind_it() {
    links(&[(
        "a.ts",
        "\
interface One { kind: 'one'; of: { x: 1 } }
interface Two { kind: 'two'; of: { x: 2 } }
interface Six { kind: 'six'; of: { x: 6 } }
type Any = One | Two | Six;
declare function isOne(it: unknown): it is One;
declare function assert(it: unknown): asserts it;
declare function next(): Any;
export function f(it: Any, two: Any, six: Any, all: Any, last: Any, some: boolean) {
  for (;;) { if (isOne(it)) break; it = next(); }
  it.of; // of = One#of.
  while (isOne(two) || two.kind === 'six') { if (some) two = next(); }
  two.of; // of = Two#of.
  switch (six.kind) { case 'one': return; case 'two': throw six; }
  six.of; // of = Six#of.
  outer: do { while (some) { if (isOne(all)) break outer; } } while (some);
  all.of; // of = One#of. & Two#of. & Six#of.
  assert(last.kind === 'two');
  try { next(); } finally { some = !some; }
  last.of; // of = Two#of.
  try { last = next(); } finally { some = !some; }
  last.of; // of = One#of. & Two#of. & Six#of.
}
",
    )]);
}

#[test]
fn calls_and_functions_change_what_is_known() {
    links(&[
        (
            "end.ts",
            "\
export declare function fail(why?: string): never;
export declare function warn(): void;
",
        ),
        (
            "a.ts",
            "\
import { fail, warn } from './end';
interface One { of: { x: 1 } }
interface Two { of: { x: 2 } }
declare function isOne(it: unknown): it is One;
export function f(it: One | Two, two: One | Two, all: One | Two) {
  if (!isOne(it)) { warn(); fail('no'); }
  it.of; // of = One#of.
  if (!isOne(two)) two.of; else fail(); // of = Two#of.
  two.of; // of = Two#of.
  if (!isOne(all)) warn();
  all.of; // of = One#of. & Two#of.
}
export function g(it: One | Two, now: One | Two, two: Two) {
  if (!isOne(it) || !isOne(now)) return;
  const later = () => { it = two; };
  it.of; // of = One#of.
  (() => { now = two; })();
  now.of; // of = One#of. & Two#of.
}
",
        ),
    ]);
}

#[test]
fn an_empty_list_has_what_is_put_into_it() {
    links(&[
        LIB,
        (
            "a.ts",
            "\
import { Item, Base, Shape } from './src/lib';
export function f(items: Item[], some: boolean) {
  const one = [], both = [], never = [];
  let other = [];
  one.push(...items);
  one[0].id; // id = Item#id.
  both.push({} as Shape);
  if (some) both[1] = new Base();
  both[0].area(); // area = Shape#area(). & Base#area().
  other = [new Base()];
  other[0].item.next; // item = Base#item., next = Item#next.
  never[0].id; // id = ?
  const made = [];
  for (const it of items) made.push({ deep: it });
  return made;
}
f([], true)[0].deep.id; // deep = f().deep., id = Item#id.
const seen = [], fill = () => seen.push(new Base());
seen.push({ item: 1 });
seen[0].item; // item = ?
const rows: { item: Item }[] = [];
rows.concat([{ item: {} as Item }]); // item = rows.item.
",
        ),
    ]);
}

#[test]
fn a_function_gets_what_all_signatures_around_it_pass() {
    links(&[(
        "a.ts",
        "\
interface Text { of: 1 } interface Digits { of: 2; more: 3 }
declare const run: { (it: (from: Text) => void): void } | { (it: (from: Digits) => void): void };
run(it => it.of); // of = Text#of. & Digits#of.
declare const lists: Text[] | Digits[];
lists.map(it => it.of); // of = Text#of. & Digits#of.
declare const either: (((from: Text) => void) | ((from: Digits) => void))[];
either[0] = it => it.of; // of = ?
Object.values({ a: {} as Text, b: {} as Digits }).map(it => it.of); // of = Text#of. & Digits#of.
",
    )]);
}

#[test]
fn awaited_setup_calls_follow_only_the_assigned_literal_and_stable_callbacks() {
    links(&[(
        "setup.ts",
        "\
export async function make() {
  async function draw() {}
  return { render: draw, async close() {} };
}
type Server = Awaited<ReturnType<typeof make>>;
let server: Server;
async function setup() { server = await make(); }
function run() {
  const read = server.render; // render = make().render.
  server.render(); // render = make().render. & make().draw().
  server.close(); // close = make().close().
}
function shadow(server: Server) {
  server.render(); // render = make().render. & ?
}
interface Other { render(): void }
let other: Other;
async function reset() { other = await make(); }
other.render(); // render = Other#render().
export async function unstable() {
  async function render() {}
  return { render, close() { this.render = async () => {}; } };
}
let unsafe: Awaited<ReturnType<typeof unstable>>;
async function init() { unsafe = await unstable(); }
unsafe.close();
unsafe.render(); // render = unstable().render. & ?
export async function thenable() {
  function render() {}
  return { render, then() {} };
}
let chained: Awaited<ReturnType<typeof thenable>>;
async function start() { chained = await thenable(); }
chained.render(); // render = thenable().render. & ?
",
    )]);
}

#[test]
fn private_awaited_factory_recovers_only_its_calls_when_a_sibling_may_mutate_this() {
    let path = "ui.spec.ts";
    let source = "\
import { test } from 'runner';
let server: Awaited<ReturnType<typeof createServer>>;
test.beforeAll(async () => { server = await createServer(); });
test.afterAll(async () => { await server.close(); });
test('one', async () => { await server.render(); });
test('two', async () => { await server.render(); });
const read = server.render;
function shadow(server: Awaited<ReturnType<typeof createServer>>) { server.render(); }
async function createServer() {
  async function render() { visit(server.url); }
  const listener = await listen();
  return { render, url: listener.url, close: listener.close };
}
";
    let files = texts(&[(path, source)]);
    let run = check::run(&TypeScript, &files, None);
    assert_eq!(run.summary.unfinished, 0);
    let doc = &run.documents[path];
    let target = doc
        .symbols
        .iter()
        .find(|s| s.ends_with("/createServer().render()."))
        .expect("private callback key");
    let marker = frigg_scip::open_candidate_symbol(TypeScript::NAME, target);
    let property = doc
        .occurrences
        .iter()
        .find(|o| o.is_definition && o.place.start_line == 11 && o.place.start_column == 11)
        .expect("shorthand property");
    let property = &doc.symbols[property.symbol as usize];
    assert_ne!(property, target);
    let hints = doc
        .occurrences
        .iter()
        .filter(|o| doc.symbols[o.symbol as usize] == marker)
        .map(|o| (o.place.start_line, o.place.start_column, o.place.end_column));
    assert_eq!(hints.collect::<Vec<_>>(), [(4, 39, 39), (5, 39, 39)]);
    for line in [4, 5] {
        assert_eq!(
            said(&run, path, line, 39),
            BTreeSet::from([property.clone(), "?".into()])
        );
    }
    assert_eq!(said(&run, path, 6, 20), BTreeSet::from([property.clone()]));

    for change in [
        "server.render = async () => {};",
        "async function reset() { server = await createServer(); }",
        "const alias = server;",
        "export { server };",
        "eval('server = other');",
    ] {
        let changed = texts(&[(path, &format!("{source}{change}\n"))]);
        let edited = check::run(&TypeScript, &changed, Some(&run));
        assert_eq!(edited.summary.unfinished, 0);
        let doc = &edited.documents[path];
        assert!(!doc.symbols.contains(&marker), "{change}");
        // Exporting the receiver can promote the property from local to a project key.
        let mut expected = said(&edited, path, 6, 20);
        expected.insert("?".into());
        assert_eq!(said(&edited, path, 4, 39), expected, "{change}");
    }
}

#[test]
fn destructured_calls_keep_the_binding_and_follow_only_proven_shorthand_callbacks() {
    links(&[
        (
            "actions.tsx",
            "\
import { useCallback as memo } from 'react';
export const actions = () => {
  const start = memo(() => {}, []); // start = actions.start().
  const stop = () => {};
  return { start, stop }; // start = actions.start. & actions.start().
};
export const other = (memo: typeof import('react').useCallback) => {
  const start = memo(() => {}, []);
  return { start };
};
",
        ),
        (
            "local.ts",
            "\
declare const useCallback: typeof import('react').useCallback;
export const local = () => {
  const start = useCallback(() => {}, []); // start = local 0
  return { start };
};
",
        ),
        (
            "editor.tsx",
            "\
import { actions as make, other } from './actions';
import { local } from './local';
export function run() {
  const { start, stop: finish } = make(); // start = local 0 & actions.start., stop = actions.stop., make = actions.
  [1].forEach(() => start()); // start = local 0 & actions.start. & actions.start().
  finish(); // finish = local 1 & actions.stop. & actions.stop().
  void start; // start = local 0
  {
    const start = () => {};
    start(); // start = local 2
  }
  const direct = make();
  direct.start(); // start = actions.start. & actions.start().
  const { start: fake } = other(memo => memo); // fake = local 4, memo = local 5
  fake(); // fake = local 4 & ?
  let { start: changed } = make();
  changed = () => {};
  changed(); // changed = local 6 & ?
  const { start: fallback = () => {} } = make();
  fallback(); // fallback = local 7 & ?
  const { start: localWrapper } = local();
  localWrapper(); // localWrapper = local 8 & ?
}
",
        ),
    ]);
}

#[test]
fn destructured_inline_arrows_require_an_unchanged_pick_from_one_fresh_literal() {
    links(&[
        (
            "factory.ts",
            "\
export function make() { return { collect: () => 1 }; }
export function other() { return { collect: () => 2 }; }
export function masked() {
  const Symbol = { key: 'collect' };
  return { collect: () => 3, [Symbol.key]: () => 4 };
}
export function overlaid() { return { collect: () => 5, ...other() }; }
export function typed(): { collect: () => number } { return { collect: () => 6 }; }
export function literal() { return { '[Symbol.key]': () => 7, collect: () => 8 }; }
",
        ),
        (
            "use.ts",
            "\
import { make, other, masked, overlaid, typed, literal } from './factory';
export function run() {
  let { collect: read } = make(); // collect = make().collect., read = local 0
  void read; // read = local 0
  read(); // read = local 0 & make().collect.
  {
    const { collect: read } = other();
    read(); // read = local 1 & other().collect.
  }
  const { collect } = make();
  collect(); // collect = local 2 & make().collect.
  let { collect: changed } = make();
  changed = () => 0;
  changed(); // changed = local 3 & ?
  function reset() { captured = () => 0; }
  let { collect: captured } = make();
  reset();
  captured(); // captured = local 5 & ?
  let { collect: fallback = () => 0 } = make();
  fallback(); // fallback = local 6 & ?
  let { collect: dynamic } = masked();
  dynamic(); // dynamic = local 7 & ?
  let { collect: spread } = overlaid();
  spread(); // spread = local 8 & ?
  const { collect: contract } = typed();
  contract(); // contract = local 9 & ?
  let { collect: cast } = make();
  (cast as any) = () => 0;
  cast(); // cast = local 10 & ?
  const Symbol = { key: 'collect' };
  let { [Symbol.key]: computed } = literal();
  computed(); // computed = local 13 & ?
}
export function uncertain() {
  let { collect: alias } = make();
  eval('alias = () => 0');
  alias(); // alias = local 14 & ?
}
",
        ),
    ]);
}

#[test]
fn named_callbacks_follow_fresh_receivers_but_not_escapes_or_namesakes() {
    links(&[
        (
            "save.ts",
            "\
declare function debounce(f: () => void): void;
export function createSaveMechanism() {
  async function saveSnippet() {} // saveSnippet = local 1
  debounce(saveSnippet); // saveSnippet = local 1
  async function saveFavorite() {} // saveFavorite = createSaveMechanism().saveFavorite().
  function scheduleSaveSnippet() {} // scheduleSaveSnippet = createSaveMechanism().scheduleSaveSnippet().
  return {
    saveSnippet: scheduleSaveSnippet, // saveSnippet = createSaveMechanism().saveSnippet., scheduleSaveSnippet = createSaveMechanism().scheduleSaveSnippet().
    saveFavorite, // saveFavorite = createSaveMechanism().saveFavorite. & createSaveMechanism().saveFavorite().
  };
}
type Actions = { run: () => void };
export function typed(): Actions { function run() {} return { run }; }
export const other = () => { function saveFavorite() {} return { saveFavorite }; };
",
        ),
        (
            "coordinator.tsx",
            "\
import { createSaveMechanism as make, typed, other } from './save';
function pick() {
  const { saveFavorite: save, saveSnippet: send } = make();
  save(); // save = local 0 & createSaveMechanism().saveFavorite. & createSaveMechanism().saveFavorite().
  send(); // send = local 1 & createSaveMechanism().saveSnippet. & createSaveMechanism().scheduleSaveSnippet().
}
declare function pass(value: unknown): void;
function setup() { const mechanism = make(); return { mechanism }; }
function shared() { const mechanism = make(); pass(mechanism); return { mechanism }; }
export function coordinator() {
  const m = make();
  const read = m.saveSnippet; // saveSnippet = createSaveMechanism().saveSnippet.
  m.saveSnippet(); // saveSnippet = createSaveMechanism().saveSnippet. & createSaveMechanism().scheduleSaveSnippet().
  m.saveFavorite(); // saveFavorite = createSaveMechanism().saveFavorite. & createSaveMechanism().saveFavorite().
  const t = setup();
  t.mechanism.saveSnippet(); // saveSnippet = createSaveMechanism().saveSnippet. & createSaveMechanism().scheduleSaveSnippet().
  t.mechanism.saveFavorite(); // saveFavorite = createSaveMechanism().saveFavorite. & createSaveMechanism().saveFavorite().
  const a = typed();
  a.run(); // run = Actions#run. & typed().run().
  const different = other();
  different.saveFavorite(); // saveFavorite = other.saveFavorite. & other.saveFavorite().
  const leaked = shared();
  leaked.mechanism.saveFavorite(); // saveFavorite = createSaveMechanism().saveFavorite. & ?
  leaked.mechanism.saveSnippet(); // saveSnippet = createSaveMechanism().saveSnippet. & ?
  const changed = setup();
  changed.mechanism.saveFavorite = () => {};
  changed.mechanism.saveFavorite(); // saveFavorite = createSaveMechanism().saveFavorite. & ?
  const replaced = make();
  replaced.saveSnippet = () => {};
  replaced.saveSnippet(); // saveSnippet = createSaveMechanism().saveSnippet. & ?
  const escaped = setup();
  pass(escaped);
  escaped.mechanism.saveFavorite(); // saveFavorite = createSaveMechanism().saveFavorite. & ?
  const mechanism = make();
  pass({ mechanism });
  return { saveFavorite: () => {
    mechanism.saveFavorite(); // saveFavorite = createSaveMechanism().saveFavorite. & ?
  } };
}
",
        ),
    ]);
}

#[test]
fn interface_methods_keep_the_contract_and_only_follow_the_actual_factory() {
    links(&[
        (
            "tables.ts",
            "\
export interface Table { findOffset(n: number): number; find(n: number): number }
export function createTable(text: string): Table {
  function findOffset(n: number) { return n + text.length }
  function find(n: number) { return n }
  return { find, findOffset }; // findOffset = Table#findOffset(). & createTable().findOffset().
}
export function alternate(): Table {
  function findOffset(n: number) { return -n }
  function find(n: number) { return n }
  return { find, findOffset };
}
",
        ),
        (
            "use.ts",
            "\
import { createTable as make, alternate, type Table } from './tables';
export function pick() {
  const { findOffset: offset } = make('');
  offset(0); // offset = local 0 & Table#findOffset(). & createTable().findOffset().
}
interface Other { findOffset(n: number): number }
declare function pass(table: Table): void;
export function check(input: Table, other: Other) {
  let table = make('abc');
  const read = table.findOffset; // findOffset = Table#findOffset().
  table.find(1); // find = Table#find(). & createTable().find().
  table.findOffset(2); // findOffset = Table#findOffset(). & createTable().findOffset().
  [1].map(n => table.findOffset(n)); // findOffset = Table#findOffset(). & createTable().findOffset().
  make('').findOffset(3); // findOffset = Table#findOffset(). & createTable().findOffset().
  const second = alternate();
  second.findOffset(4); // findOffset = Table#findOffset(). & alternate().findOffset().
  input.findOffset(5); // findOffset = Table#findOffset(). & ?
  other.findOffset(6); // findOffset = Other#findOffset().
  const escaped = make('');
  pass(escaped);
  escaped.findOffset(7); // findOffset = Table#findOffset(). & ?
  function replace() { changed = alternate(); }
  let changed = make('');
  replace();
  changed.findOffset(8); // findOffset = Table#findOffset(). & ?
  let saved: Table;
  (saved = make('')).findOffset(9); // findOffset = Table#findOffset(). & ?
  let overwritten = make('');
  overwritten.findOffset = n => 2 * n;
  overwritten.findOffset(10); // findOffset = Table#findOffset(). & ?
}
",
        ),
    ]);
}

#[test]
fn captured_module_receivers_require_a_private_unescaped_const_and_a_direct_factory() {
    links(&[
        (
            "tables.ts",
            "\
export interface Table { find(n: number): number }
export function createTable(text: string): Table {
  function find(n: number) { return n + text.length }
  return { find };
}
export function other(): Table { function find(n: number) { return -n } return { find }; }
",
        ),
        (
            "tables.bench.ts",
            "\
import { createTable as make, other, type Table } from './tables';
declare function bench(run: () => void): void;
declare const cache: { get(key: string): Table };
declare const flag: boolean;
const table = make('abc');
const escaped = make('');
const changed = make('');
const shared = make('');
let mutable = make('');
const cached = cache.get('abc');
const ambiguous = flag ? make('') : other();
let saved: Table;
const leaked = (saved = make(''));
bench(() => {
  for (let i = 0; i < 3; ++i) table.find(i); // table = table., find = Table#find(). & createTable().find().
  escaped.find(1); // find = Table#find(). & ?
  changed.find(2); // find = Table#find(). & ?
  shared.find(3); // find = Table#find(). & ?
  mutable.find(4); // find = Table#find(). & ?
  cached.find(5); // find = Table#find(). & ?
  ambiguous.find(6); // find = Table#find(). & ?
  leaked.find(7); // find = Table#find(). & ?
});
function shadow(table: Table) { table.find(8); } // find = Table#find(). & ?
const alias = escaped;
changed.find = n => -n;
export { shared };
",
        ),
    ]);
}

#[test]
fn returned_callbacks_allow_receiver_independent_inline_methods() {
    links(&[
        (
            "queue.ts",
            "\
export interface Queue<T> { push(batch: T[]): Promise<void>; drain(): Promise<void>; close(): Promise<void> }
export function create<T>(send: (batch: T[]) => Promise<void>): Queue<T> {
  function push(batch: T[]): Promise<void> { return send(batch); } // push = create().push().
  return { push, async drain() {}, async close() {} }; // push = Queue#push(). & create().push().
}
export function alternate<T>(): Queue<T> {
  async function push(batch: T[]) {}
  return { push, async drain() {}, async close() {} };
}
export function mutable<T>(): Queue<T> {
  async function push(batch: T[]) {}
  return { push, async drain() {}, async close() {
    const reset = () => { this.push = async () => {}; };
    reset();
  } };
}
export function computed<T>(): Queue<T> {
  async function push(batch: T[]) {}
  const Symbol = { key: 'push' };
  return { push, async drain() {}, async close() {}, async [Symbol.key]() {} };
}
",
        ),
        (
            "use.ts",
            "\
import { create, alternate, mutable, computed, type Queue } from './queue';
declare function pass(queue: Queue<string>): void;
export async function check(input: Queue<string>) {
  let batches: string[][] = [];
  let queue = create<string>(async batch => {
    batches.push(batch); // push = -
  });
  const first = queue.push(['a']); // push = Queue#push(). & create().push().
  await queue.push(['b']); // push = Queue#push(). & create().push().
  const mixed = create<string>(async () => {});
  await mixed.drain(); // drain = Queue#drain().
  await mixed.push(['c']); // push = Queue#push(). & create().push().
  await mixed.close(); // close = Queue#close().
  const other = alternate<string>();
  other.push([]); // push = Queue#push(). & alternate().push().
  input.push([]); // push = Queue#push(). & ?
  const escaped = create<string>(async () => {});
  pass(escaped);
  escaped.push([]); // push = Queue#push(). & ?
  const changed = create<string>(async () => {});
  changed.push = async () => {};
  changed.push([]); // push = Queue#push(). & ?
  const unsafe = mutable<string>();
  await unsafe.close();
  unsafe.push([]); // push = Queue#push(). & ?
  const masked = computed<string>();
  masked.push([]); // push = Queue#push(). & ?
}
",
        ),
    ]);
}

#[test]
fn renamed_callback_hints_open_only_the_target_spelling_at_the_written_call() {
    let files = texts(&[
        (
            "save.ts",
            "\
export function make() { function scheduleSaveSnippet() {} return { saveSnippet: scheduleSaveSnippet }; }
export function other() { function scheduleSaveSnippet() {} return { saveSnippet: scheduleSaveSnippet }; }
export type SaveMechanism = ReturnType<typeof make>;
",
        ),
        (
            "scheduler.ts",
            "\
import { make, type SaveMechanism } from './save';
export function flush(m: Pick<SaveMechanism, 'saveSnippet'>) {
  void m.saveSnippet;
  m.saveSnippet();
  const fresh = make();
  fresh.saveSnippet();
}
",
        ),
    ]);
    let run = check::run(&TypeScript, &files, None);
    assert_eq!(run.summary.unfinished, 0);
    let target = run.documents["save.ts"]
        .symbols
        .iter()
        .find(|s| s.ends_with("/make().scheduleSaveSnippet()."))
        .expect("the returned function has its own key");
    let marker = frigg_scip::open_candidate_symbol(TypeScript::NAME, target);
    let open = frigg_scip::open_symbol(&TypeScript, "scheduleSaveSnippet");
    let doc = &run.documents["scheduler.ts"];
    let hints = doc.occurrences.iter().filter_map(|o| {
        let s = &doc.symbols[o.symbol as usize];
        let p = o.place;
        s.starts_with(OPEN_PREFIX)
            .then_some((p.start_line, p.start_column, p.end_column, s))
    });
    assert_eq!(
        hints.collect::<Vec<_>>(),
        [(3, 4, 4, &marker), (3, 4, 15, &open)]
    );
    assert_eq!(
        said(&run, "scheduler.ts", 3, 4),
        BTreeSet::from(["make().saveSnippet.".into(), "?".into()])
    );
    let guess = Guess {
        symbol: target,
        name: "scheduleSaveSnippet",
        before: "  m.",
        written: "saveSnippet",
        after: "();",
    };
    assert!(TypeScript.can_guess(&guess));
    assert!(!TypeScript.can_guess(&Guess {
        after: ";",
        ..guess
    }));
}

#[test]
fn renamed_callbacks_require_stable_local_bindings_and_static_keys() {
    links(&[(
        "actions.ts",
        "\
type Actions = { save: () => void };
export function typed(): Actions { function schedule() {} return { 'save': schedule }; }
export function shadowed() {
  function schedule() {} // schedule = local 0
  {
    function schedule() {} // schedule = shadowed().schedule().
    return { save: schedule }; // schedule = shadowed().schedule().
  }
}
export function changed() { schedule = () => {}; function schedule() {} return { save: schedule }; }
export function dynamic() { function schedule() { this.save = () => {}; } return { save: schedule }; }
export function computed(key: string) { function schedule() {} return { save: schedule, [key]: () => {} }; }
export function parent() {
  function schedule() {}
  function nested() { return { save: schedule }; } // save = local 5, schedule = parent().schedule().
  const inner = nested();
  inner.save(); // save = local 5
  return { save: schedule };
}
export function exercise() {
  const a = typed();
  a.save(); // save = Actions#save. & typed().schedule().
  const b = shadowed();
  b.save(); // save = shadowed().save. & shadowed().schedule().
  const c = changed();
  c.save(); // save = changed().save. & ?
  const d = dynamic();
  d.save(); // save = dynamic().save. & ?
  const e = computed('save');
  e.save(); // save = computed().save. & ?
}
",
    )]);
}

#[test]
fn named_callbacks_require_a_single_stable_implementation_and_owner() {
    links(&[(
        "actions.ts",
        "\
type Actions = { run: () => void };
export function unsafe() {
  function run() {}
  function reset() { const write = () => { this.run = () => {}; }; write(); }
  return { run, reset };
}
export function changed() { run = () => {}; function run() {} return { run }; }
export function replaced() { function run() {} return { run }; }
replaced = () => ({ run() {} });
export function overload(): Actions;
export function overload(): Actions { function run() {} return { run }; }
export function signatures() { function run(): void; function run() {} return { run }; }
export function alternate(b: boolean): Actions {
  function run() {}
  if (b) return { run };
  return { run: () => {} };
}
export function explicit() { function run(this: Actions) {} return { run }; }
export function parent() {
  function run() {}
  function nested(): Actions { return { run }; }
  const captured = nested();
  captured.run(); // run = Actions#run.
  return { run };
}
export function exercise() {
  const a = unsafe();
  a.reset();
  a.run(); // run = unsafe().run. & ?
  const b = changed();
  b.run(); // run = changed().run. & ?
  const c = replaced();
  c.run(); // run = replaced().run. & ?
  const d = overload();
  d.run(); // run = Actions#run.
  const e = signatures();
  e.run(); // run = signatures().run. & ?
  const f = alternate(true);
  f.run(); // run = Actions#run.
  const g = explicit();
  g.run(); // run = explicit().run. & ?
  const h = parent();
  h.run(); // run = parent().run. & parent().run().
}
",
    )]);
}

#[test]
fn typed_wrappers_forward_calls_to_their_own_pick_and_the_shared_callback() {
    links(&[
        (
            "hooks.tsx",
            "\
import { useCallback } from 'react';
type Result = { run: () => Promise<void>; busy: boolean };
const actions = (format: string): Result => {
  const run = useCallback(async () => { void format; }, [format]); // run = actions.run().
  return { run, busy: false }; // run = Result#run. & actions.run().
};
type Csv = { exportCsv: () => Promise<void>; busy: boolean };
export const csv = (): Csv => {
  const { run: exportCsv, busy } = actions('csv'); // run = Result#run., exportCsv = csv.exportCsv().
  return { exportCsv, busy }; // exportCsv = Csv#exportCsv. & csv.exportCsv()., busy = local 1 & Csv#busy.
};
type Sql = { exportSql: () => Promise<void> };
export const sql = (): Sql => {
  const { run: exportSql } = actions('sql'); // run = Result#run., exportSql = sql.exportSql().
  return { exportSql }; // exportSql = Sql#exportSql. & sql.exportSql().
};
export const renamed = (): Sql => {
  const { run } = actions('sql');
  return { exportSql: run }; // exportSql = Sql#exportSql., run = renamed.run().
};
declare function unrelated(): Result;
export const other = (): Sql => {
  const { run: exportSql } = unrelated();
  return { exportSql };
};
export const fallback = (): Sql => {
  const { run: exportSql = async () => {} } = actions('sql');
  return { exportSql };
};
",
        ),
        (
            "editor.tsx",
            "\
import { csv, sql, other, fallback } from './hooks';
export function editor() {
  const { exportCsv } = csv(); // exportCsv = local 0 & Csv#exportCsv.
  const { exportSql: send } = sql(); // exportSql = Sql#exportSql., send = local 1
  [1].forEach(() => exportCsv()); // exportCsv = local 0 & Csv#exportCsv. & csv.exportCsv(). & Result#run. & actions.run().
  send(); // send = local 1 & Sql#exportSql. & sql.exportSql(). & Result#run. & actions.run().
  void send; // send = local 1
  const { exportSql: fake } = other();
  fake(); // fake = local 2 & ?
  const { exportSql: uncertain } = fallback();
  uncertain(); // uncertain = local 3 & ?
}
",
        ),
        (
            "menu.tsx",
            "\
import { csv, sql, renamed } from './hooks';
export function menu() {
  const { exportCsv, busy } = csv();
  const { exportSql } = sql();
  if (!busy) exportCsv(); // exportCsv = local 0 & Csv#exportCsv. & csv.exportCsv(). & Result#run. & actions.run().
  exportSql(); // exportSql = local 2 & Sql#exportSql. & sql.exportSql(). & Result#run. & actions.run().
  const direct = csv();
  direct.exportCsv(); // exportCsv = Csv#exportCsv. & csv.exportCsv(). & Result#run. & actions.run().
  const alternate = renamed();
  alternate.exportSql(); // exportSql = Sql#exportSql. & renamed.run(). & Result#run. & actions.run().
}
",
        ),
    ]);
}

#[test]
fn templates_and_other_rare_code_have_types() {
    links(&[
        (
            "a.tsx",
            "\
interface Props { size: number }
const Props = 1;
declare const styled: { div<P>(text: TemplateStringsArray, ...values: any[]): { size: P } };
export const Box = styled.div<Props>`${Props}`; // styled = styled., div = styled.div()., Props = Props#
Box.size.size; // Box = Box., size = styled.div().size.
export const is = 1 < Props; // Props = Props.
export const two = (styled.div<Props & Props>`a`).size.size; // Props = Props#, size = styled.div().size.
declare namespace A { namespace B { interface C { size: 1 } } interface B { C: 2 } }
declare const it: { of?: A.B.C }, x: A.B.C;
export const sum = 1 + it.of!.size; // of = it.of., size = A/B/C#size.
export const all = it as A.B.C; // it = it., A = A/, B = A/B/, C = A/B/C#
all.size; // all = all., size = A/B/C#size.
declare function open(): { size: Props };
export async function f(many: Props[], later: AsyncIterable<Props>) {
  using x = open();
  x.size.size; // x = local 6, size = local 3
  for (await using one of many) one.size; // one = local 7, size = Props#size.
  for await (const one of later) one.size; // one = local 8, size = Props#size.
}
declare function isProps(it: unknown): it is Props;
export function g(one: Props | string) {
  if (isProps(one) && it.of!.size) // size = A/B/C#size.
    one.size; // size = Props#size.
}
",
        ),
        ("b.ts", "export interface Item { id: import('./a').Props }\n"),
        (
            "c.ts",
            "\
type Item = import('./b').Item; // Item = Item#
declare const item: Item, key: keyof import('./b').Item;
item.id; // item = item., id = Item#id.
class Box<in out T> { accessor held!: T; static accessor all: Box<Item>[] = [] }
Box.all[0].held.id; // all = Box#all., held = Box#held., id = Item#id.
",
        ),
    ]);
}

#[test]
fn a_call_means_the_signature_that_fits() {
    links(&[(
        "a.ts",
        "\
interface Text { text: 1 } interface Digits { digits: 1 }
declare function read(from: string): Text;
declare function read(from: number): Digits;
declare function read(from: { deep: Text }, run: (it: Text) => void): Text;
read('a').text; read(1).digits; // text = Text#text., digits = Digits#digits.
read({ deep: null! }, it => it.text); // text = Text#text.
declare const either: string | number;
read(either as any).text; // text = Text#text.
read(either).text; // text = ?
",
    )]);
}

#[test]
fn an_overload_takes_what_its_parameters_say() {
    let code = "\
interface One { one: 1; two: 3 } interface Two { two: 2 }
interface Options { size?: number; depth?: number }
declare function text(from: string): One;
declare function text(from: string | undefined): Two;
declare const from: { sure: string; maybe?: string };
text(from.sure).one; // one = One#one.
declare function list(all: string[]): One;
declare function list(all: readonly string[]): Two;
declare const fixed: readonly string[], free: string[];
list(free).one; // one = One#one.
list(fixed).two; // two = Two#two.
declare function weak(with_: Options): One;
declare function weak(with_: { other: number }): Two;
weak({ size: 1 }).one; // one = One#one.
weak({ other: 1 }).two; // two = Two#two.
declare const other: { other: number };
weak(other).two; // two = Two#two.
declare function nested(all: { type: 'a'; with?: Options }): One;
declare function nested(all: { type: 'b'; with?: Options & { more?: 1 } }): Two;
nested({ type: 'b', with: { depth: 1 } }).two; // depth = Options#depth., two = Two#two.
export const last = <T extends One>(all: readonly T[], start: Two) =>
  all.reduce((sum, it) => sum, start).two; // two = Two#two.
interface Wide { a: number } interface Narrow { a: 1 }
declare const narrow: Narrow, see: (it: Wide) => unknown;
declare function key<T>(all: readonly T[], by: (it: T) => unknown): T;
";
    let strict = "\
text(from.maybe).two; // two = Two#two.
key([narrow], see).a; // a = Narrow#a.
";
    let loose = "\
text(from.maybe).two; // two = One#two.
key([narrow], see).a; // a = Wide#a.
";
    links(&[
        (
            "strict/tsconfig.json",
            r#"{ "compilerOptions": { "strict": true } }"#,
        ),
        ("strict/a.ts", &format!("export {{}};\n{code}{strict}")),
        // Loose mode permits nullable inputs without explicit null types.
        (
            "loose/tsconfig.json",
            r#"{ "compilerOptions": { "strict": false } }"#,
        ),
        ("loose/a.ts", &format!("export {{}};\n{code}{loose}")),
    ]);
}

#[test]
fn of_types_with_the_same_members_one_counts() {
    links(&[(
        "a.ts",
        "\
interface One { v: number } interface Two { v: number }
declare const one: One, two: Two;
const own = { v: 1 };
declare function pick<T>(a: T, b: T): T;
pick(one, two).v; // v = Two#v.
pick(two, own).v; // v = own.v.
pick({ v: 1, w: 2 }, one).v; // v = One#v.
const all = [one, { v: 2 }];
all[0].v; // v = One#v.
const many = [{ v: 1 }, { v: 2 }, { v: 3 }, { v: 4 }, { v: 5 }, { v: 6 }, { v: 7 }, { v: 8 }, { v: 9 }];
many[8].v; // v = many.v.
// The compiler takes the one that it met first anywhere, so both are named.
[own, one][0].v; // v = own.v. & One#v.
interface Late { v: string }
declare const late: Late;
[own, late][0].v; // v = own.v. & Late#v.
interface Rest { id: string }
type A = { type: 'a'; id: string };
type B = { type: 'b' } & Rest;
declare const a: (A | B) & { type: 'a' };
declare const b: (A | B) & { type: 'b' };
a.id; // id = A#id.
b.id; // id = Rest#id.
interface More { inner: A; more: 1 } interface Other { more: 2 }
declare const c: (More & { inner: B }) | Other;
c.more; // more = More#more. & Other#more.
interface Word { kind: 'w'; more: 1 }
declare const d: (Word & { kind: number }) | Other;
d.more; // more = Other#more.
",
    )]);
}

#[test]
fn a_key_is_its_own_where_nothing_declares_it() {
    links(&[(
        "a.ts",
        "\
interface Known { id: number }
declare function save(known: Known, anything: unknown, more: any): void;
save({ id: 1 }, null, null); // id = Known#id.
save(null!, { id: 1 }, null); // id = local 3
save(null!, null, { id: { id: 1 } }); // id = local 4
save(null!, { it: { id: 1 } }, null); // it = local 6, id = local 7
interface Action { payload: Known }
type Reducers<S> = { [name: string]: (state: S, action: Action) => S };
type Checked<S, R> = { [K in keyof R]: R[K] };
declare function slice<S, R extends Reducers<S>>(from: { start: S; all: Checked<S, R> & R }): { [K in keyof R]: K };
const made = slice({ start: 1, all: {
  add(state, action) { return state + action.payload.id }, // payload = Action#payload., id = Known#id.
  drop(state) { return state },
} });
made.add; // add = made.all.add().
made.drop; // drop = made.all.drop().
",
    )]);
}

#[test]
fn an_object_belongs_to_the_type_that_takes_it_in() {
    links(&[(
        "a.ts",
        "\
interface Word { kind: 'text'; value: string } interface Mix { kind: 'mix'; parts?: number }
declare const all: (Word | Mix)[], found: Map<string, Word[]>;
declare function put(one: Word | Mix | null): void;
put({ kind: 'text', value: '' }); // value = Word#value.
put({ kind: 'mix', parts: undefined }); // parts = Mix#parts.
const words: Word[] = all.map(it => it.kind === 'mix' ? { kind: 'text', value: '' } : it); // value = Word#value.
all.map(it => it.kind === 'mix' ? { kind: 'text' as const, value: '' } : it); // value = Word#value.
all.map(it => it.kind === 'mix' ? { kind: 'text', extra: 1 } : it); // extra = local 5
all.flatMap(it => it.kind === 'mix' ? [it] : [{ kind: 'mix' as const, parts: 1 }]); // parts = Mix#parts.
all.flatMap(it => [{ extra: 1 }]); // extra = local 8
const texts = found.get('a') ?? [];
texts[0].value; // value = Word#value.
texts.push({ kind: 'text', value: '' }); // value = Word#value.
",
    )]);
}

#[test]
fn contextual_object_arguments_mark_the_function_but_not_the_property_or_shadow() {
    let path = "entries.ts";
    let source = "\
interface Entry { selectors: () => string[] }
interface Other { render: () => string[] }
declare function take(entry: Other): void;
export function build() {
  const list: Entry[] = [];
  function selectors() {
    let selectors: string[] = [];
    return selectors;
  }
  list.push({ selectors });
  take({ render: selectors });
  return list;
}
build()[0].selectors();
";
    let run = check::run(&TypeScript, &texts(&[(path, source)]), None);
    assert_eq!(run.summary.unfinished, 0);
    let doc = &run.documents[path];
    let callback = said(&run, path, 5, 11);
    let symbol = callback.first().expect("local function");
    assert!(symbol.starts_with("local "));
    let marker = frigg_scip::escape_symbol(TypeScript::NAME, &format!("local {path}:{symbol}"));
    let open = doc.occurrences.iter().filter_map(|o| {
        let s = &doc.symbols[o.symbol as usize];
        let p = o.place;
        s.starts_with(OPEN_PREFIX)
            .then_some((p.start_line, p.start_column, p.end_column, s))
    });
    assert_eq!(
        open.collect::<Vec<_>>(),
        [(9, 14, 14, &marker), (10, 9, 9, &marker)]
    );
    let array = said(&run, path, 6, 8);
    assert_ne!(array, callback);
    assert_eq!(said(&run, path, 7, 11), array);
    let mut property = BTreeSet::from(["Entry#selectors.".into()]);
    assert_eq!(said(&run, path, 13, 11), property);
    assert_eq!(
        said(&run, path, 10, 9),
        BTreeSet::from(["Other#render.".into()])
    );
    assert_eq!(said(&run, path, 10, 17), callback);
    property.extend(callback);
    assert_eq!(said(&run, path, 9, 14), property);
}

#[test]
fn returned_literals_and_unproven_object_arguments_do_not_mark_escapes() {
    let path = "control.ts";
    let source = "\
interface Entry { run: () => void }
export function make(): Entry {
  function run() {}
  return { run };
}
export function use(handler: () => void, sink: (input: unknown) => void) {
  const fresh = make();
  fresh.run();
  function stable() {}
  const kept: Entry = { run: stable };
  sink({ run: stable });
  function changed() {}
  changed = () => {};
  const list: Entry[] = [];
  list.push({ run: changed });
  list.push({ run: handler });
}
";
    let run = check::run(&TypeScript, &texts(&[(path, source)]), None);
    assert_eq!(run.summary.unfinished, 0);
    let doc = &run.documents[path];
    assert!(
        !doc.occurrences
            .iter()
            .any(|o| !o.is_definition && o.place.start_column == o.place.end_column)
    );
    assert_eq!(
        said(&run, path, 7, 8),
        BTreeSet::from(["Entry#run.".into(), "make().run().".into()])
    );
}

#[test]
fn contextual_accessors_define_separate_bodies_beside_the_contract() {
    links(&[(
        "view.ts",
        "\
export interface View { readonly label: string; value: string; reset(): void; format(): string }
export function make(): View {
  function format() { return 'text' }
  return {
    get label() { return format() }, // label = View#label. & local 0, format = make().format().
    get value() { return '' }, // value = View#value. & local 1
    set value(next: string) {}, // value = View#value. & local 2
    reset() {}, // reset = View#reset().
    format,
  }
}
make().label; // label = View#label.
make().value; // value = View#value.
",
    )]);
}

#[test]
fn object_keys_keep_every_union_member_not_missing_a_required_key() {
    links(&[
        ("types.ts", "\
interface Summary { summary: string }
export interface Grep extends Summary { matches: string[]; payload?: string }
export interface List extends Summary { files: string[]; payload?: string }
export interface Read extends Summary { files: string[]; include?: string[]; payload?: string }
export type Result = string | Grep | List | Read;
export interface Call { result: Result | undefined }
"),
        ("view.tsx", "\
import type { Call, Result } from './types';
const calls: Call[] = [
  { result: { summary: 'read', payload: 'data', files: ['a'] } }, // payload = List#payload. & Read#payload., files = List#files. & Read#files.
  { result: { summary: 'find', payload: 'data', matches: [] } }, // payload = Grep#payload.
];
declare const extra: any;
const mixed: Result = { ...extra, summary: 'read', payload: 'data', files: [] }; // payload = Grep#payload. & List#payload. & Read#payload.
interface PayloadResult { payload: string }
interface ViewParts { payload?: string }
declare function hasPayload(value: unknown): value is PayloadResult;
export function render(value: unknown, view: ViewParts) {
  if (hasPayload(value)) return value.payload; // payload = PayloadResult#payload.
  return view.payload; // payload = ViewParts#payload.
}
"),
    ]);
}

#[test]
fn a_type_parameter_is_what_the_call_gives_it() {
    links(&[(
        "a.ts",
        "\
interface Base { id?: string }
interface Settings { id?: string; enter?: (x: number) => void }
declare function machine<T extends Base>(from: T & Settings): T;
interface Narrow { a: 1 }
declare const narrow: Narrow;
const made = machine({ id: 'q', own: 1, enter(x) {} }); // id = Settings#id. & made.id., enter = Settings#enter. & made.enter().
made.id; made.own; // id = made.id., own = made.own.
declare function first<T extends any[]>(...all: T): T;
first(narrow, made)[0].a; // a = Narrow#a.
first(narrow, made)[1].own; // own = made.own.
function copy<T extends Narrow, L extends Narrow[]>(given: Set<T>, more: L) {
  [...given.values()][0].a; // a = Narrow#a.
  [...given, ...more].map(one => one.a); // a = Narrow#a.
}
interface Entry { kind: 'open' | 'done'; n: number } interface Fixed { readonly n: number }
declare const entries: Map<string, Entry>, fixed: Map<string, Fixed>;
declare function insert<K, V>(into: Map<K, V>, key: K, make: () => V): V;
const entry = insert(entries, 'a', () => ({ kind: 'open', n: 1 }));
entry.n; // n = entry.n.
const other = insert(fixed, 'a', () => ({ n: 1 }));
other.n; // n = Fixed#n.
",
    )]);
}

/// Prefer a common argument type before using callback inputs to infer a shared `T`.
/// `readonly` affects the choice between compatible candidates.
#[test]
fn arguments_agree_on_one_type() {
    links(&[
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "strict": true } }"#,
        ),
        (
            "a.ts",
            "\
interface Animal { name: string }
interface Dog extends Animal { name: 'dog'; bark: 1 }
interface Cat extends Animal { name: 'cat'; meow: 1 }
declare const dog: Dog, cat: Cat, animal: Animal;
declare function pick<T>(a: T, b: T, by?: (value: T) => void): T;
pick(dog, dog, (value: Animal) => {}).name; // name = Dog#name.
pick(dog, animal, (value: Animal) => {}).name; // name = Animal#name.
pick(dog, cat, (value: Animal) => {}).name; // name = Animal#name.
pick(dog, cat, (value: Dog | Cat) => {}).name; // name = Dog#name. & Cat#name.
pick(dog, null, (value: Animal) => {}).name; // name = Animal#name.
interface Size { count: number }
interface Fixed { readonly count: number }
interface One { readonly count: 1 }
declare const size: Size, fixed: Fixed, one: One;
pick(size, fixed).count; // count = Fixed#count.
pick(fixed, size).count; // count = Fixed#count.
pick(one, size).count; // count = Size#count.
pick(size, one).count; // count = Size#count.
",
        ),
    ]);
}

/// Missing members count as outside only when no project declaration can supply them.
#[test]
fn what_could_be_a_member_of_the_project_stays_open() {
    links(&[(
        "a.ts",
        "\
import { spy, cache } from 'installed';
class Filter { catch() {} constructor(readonly own: number) {} name = '' }
declare const filter: Filter, all: Record<string, Filter>;
(filter as unknown as Record<string, unknown>).catch; // catch = ?
all.own.own; all['own'].own; // own = ?
all.x.own; const { own } = all; // own = Filter#own.
all.unheard; // unheard = -
spy().own; spy.own.own; // own = -
spy().calls[0][0].own; // own = ?
spy.calls.at(-1)[0].own; // own = ?
for (const [one] of spy.calls) one.own; // own = ?
cache(filter).own; // own = ?
async function load() {
  const answer = await fetch('');
  (await answer.json()).own; // own = ?
  answer.own; // own = -
}
declare function put(value: { [key: string]: any } | (() => string) | string[]): void;
put({ name: 1 }); // name = local 4
",
    )]);
}

#[test]
fn what_leads_into_the_project_is_not_from_outside() {
    links(&[
        (
            "types.ts",
            "\
import 'installed';
declare module 'installed' { interface Request { user: { name: string } } }
declare global { var cache: 1 | undefined }
",
        ),
        ("old.js", "exports.format = () => ({ currency: 1 });\n"),
        (
            "a.ts",
            "\
import type { Request } from 'installed';
import * as old from './old';
import { settings } from '@/old';
globalThis.cache; // cache = global/cache.
window['cache']; // cache = ?
globalThis.unheard; // unheard = -
function handle(request: Request<{ title: string }>, plain: Request) {
  request.user.name; // name = installed/Request#user.name.
  request.body.title; // title = ?
  plain.body.title; // title = -
}
old.format().currency; // format = ?, currency = ?
settings.theme; // settings = ?, theme = ?
const { color } = settings; // color = color. & ?
import('./old').then(old => old.format()); // format = ?
require('./old').format; // format = ?
jest.requireActual('@/old').format; // format = ?
require('installed').format; // format = -
",
        ),
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["./*"] } } }"#,
        ),
        ("lib/tools.ts", "export const tools = 1;\n"),
        (
            "b.ts",
            "\
import * as old from 'lib/old';
import * as other from 'other/old';
old.format; // old = ?, format = ?
other.format; // other = -, format = -
",
        ),
    ]);
    // An external predicate alone cannot establish a project type.
    links(&[(
        "a.ts",
        "\
import type { Tool } from 'installed';
interface Own { own: string }
function use(tool: Tool & Own, other: (Tool & Own) | null) {
  const answer = tool.isReady(1);
  if (answer) tool.own; // own = Own#own.
  if (other?.isReady(1)) other.own; // own = Own#own.
}
",
    )]);
}

/// Generic variance depends on input and output positions across mutually recursive types.
#[test]
fn generic_types_can_lead_to_each_other() {
    let mut code = "interface Item { id: number }\n".to_owned();
    for at in 0..10 {
        let others = [1, 3, 7].map(|next| (at + next) % 10);
        let others = others.map(|next| format!("to{next}: Node{next}<T>"));
        let others = others.join("; ");
        code += &format!("interface Node{at}<T> {{ value: T; on: (it: T) => void; {others} }}\n");
    }
    code += "\
declare function open<T>(node: Node0<T>): T;
declare const node: Node0<Item>;
open(node).id; // id = Item#id.
";
    links(&[("a.ts", &code)]);
}

/// Repeated overload checks should not repeatedly expand the large union.
#[test]
fn many_values_of_large_types_are_no_problem() {
    let texts = (0..400).map(|at| format!("'{at}'")).collect::<Vec<_>>();
    let mut code = format!("type Text = {};\n", texts.join(" | "));
    code += "declare function take(from: { x: string }): 1;\n";
    code += "declare function take(from: { x: number }): { found: 1 };\n";
    for at in 0..1500 {
        code += &format!("take(null! as Text & {{ x: {at} }}).found; // found = take().found.\n");
    }
    links(&[("a.ts", &code)]);
}

#[test]
fn declarations_in_several_places_are_one() {
    links(&[
        LIB,
        ("types.d.ts", "interface Shared { one: number }\ndeclare const shared: Shared;\ndeclare module '*.css' { const names: { root: string }; export default names }\n"),
        ("more.ts", "import './src/lib';\ndeclare module './src/lib' { interface Item { added: Item } }\ndeclare global { interface Shared { two: Shared } }\n"),
        ("a.ts", "\
import { Item } from './src/lib';
import names from './a.css';
export const item = {} as Item;
item.added.id; shared.two.one; names.root; // added = Item#added., id = Item#id., two = global/Shared#two., one = Shared#one.
namespace Space { export const far = item }
namespace Space { export const near = far.next } // far = Space/far., next = Item#next.
Space.near.id; // near = Space/near., id = Item#id.
"),
    ]);
}

#[test]
fn elements_are_calls_of_their_component() {
    links(&[
        ("card.tsx", "\
export interface Props { title: string; onPick?: (one: Picked) => void }
export interface Picked { id: number }
export function Card({ title }: Props) { return <b>{title}</b> }
"),
        ("a.tsx", "\
import * as parts from './card';
import { Card } from './card';
export const one = <Card title='a' onPick={it => it.id} />; // Card = Card()., title = Props#title., onPick = Props#onPick., id = Picked#id.
export const two = <parts.Card title='a'><p id='b' /></parts.Card>; // Card = Card()., p = -, id = -
"),
    ]);
}

#[test]
fn code_that_is_not_certain_stays_open() {
    links(&[
        LIB,
        (
            "a.ts",
            "\
import { Item } from './src/lib';
declare const item: Item;
export function f(some, key: string) {
  some.id; item[key].id; // some = local 0, id = ?, key = local 1
  item.area; // area = ?
}
",
        ),
        // The missing `Kind` constraint affects literal inference for `kind`.
        (
            "c.ts",
            "\
import { Kind } from './gone';
declare function make<T extends Kind>(kind: T): T extends 'one' ? { same: 1 } : { same: 2 };
make('one').same; // make = make()., same = ?
",
        ),
        // Missing `Kind` prevents discrimination; `Settings` may add members to `more`.
        (
            "d.ts",
            "\
import { Kind, Settings } from './gone';
interface One { kind: Kind.One; value: number }
interface Two { kind: Kind.Two; value: number }
declare function take(message: One | Two): void;
take({ kind: Kind.One, value: 1 }); // value = ? & local 2
interface More { known?: 1 }
declare function start<T>(options: T & Settings & { more?: More }): void;
start({ more: { known: 1, other: 2 } }); // known = More#known. & local 7, other = ? & local 8
start({ go: () => ({ to: 1 }) }); // to = ? & local 10
",
        ),
        // Malformed code may hide declarations that would shadow these names.
        (
            "b.ts",
            "\
import { list } from './src/lib';
list[0].id; // list = list., id = Item#id.
let own other;
own.id; // own = ?, id = ?
function twice() {
  const once = list, same = list;
  const same = list;
  once[0].id; same[0].id; // once = local 0, same = ?
}
",
        ),
        // Two workspace packages have the same name.
        ("package.json", r#"{ "name": "root", "workspaces": ["*"] }"#),
        ("one/package.json", r#"{ "name": "twice", "main": "a.ts" }"#),
        ("one/a.ts", "export const same = 1;\n"),
        ("two/package.json", r#"{ "name": "twice", "main": "a.ts" }"#),
        ("two/a.ts", "export const same = 1;\n"),
        ("three/a.ts", "import { same } from 'twice'; // same = ?\n"),
    ]);
}

#[test]
fn half_typed_code_says_nothing_wrong() {
    links(&[
        LIB,
        ("own.ts", "\
import { Base, Item } from './src/lib';
export class Own extends Base { // Base = Base#
  item!: Item; // Item = Item#
  mak( {
    const half = 1
  }
  use() { this.item.id; this.area; this.made; } // item = Own#item., id = Item#id., area = ?, made = ?
}
export const whole = new Own(); // Own = Own#
"),
        ("add.ts", "\
declare global { interface Window { added?: string; half?: ( } }
export function outer() { return 1; }
export functio later() { return 1; }
export function early(some: number): {
  outer(some)
  return outer()
}
"),
        ("use.ts", "\
import { whole, late } from './own'; // whole = whole., late = ?
import { outer, later, early } from './add'; // outer = outer()., later = ?, early = ?
whole.item.id; whole.area; whole.mak; // item = Own#item., id = Item#id., area = ?, mak = ?
window.half; window.title; // half = ?, title = -
"),
        // The unterminated template literal may hide a declaration of `area`.
        (
            "text.ts",
            "\
import { Base } from './src/lib';
export class Text extends Base {
  run(text: string) { this.area(); } // area = ?
  skip() {
    this.run(
      `
  }
  area() { return 2; }
  last() { this.run(`x`); }
}
",
        ),
    ]);
}

#[test]
fn damaged_settings_say_nothing() {
    links(&[
        LIB,
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "paths": { "~/*": ["./sr "#,
        ),
        (
            "a.ts",
            "\
import { Base } from './src/lib'; // Base = Base#
import { Item } from '~/lib'; // Item = ?
import { other } from 'other'; // other = ?
",
        ),
        // The incomplete manifest may declare the imported package name.
        ("packages/half/package.json", r#"{ "name": "@acme/ha "#),
        ("package.json", r#"{ "workspaces": ["packages/*"] }"#),
        ("packages/app/package.json", r#"{ "name": "app" }"#),
        ("packages/app/tsconfig.json", "{}"),
        (
            "packages/app/a.ts",
            "\
import { half } from '@acme/half'; // half = ?
import { whole } from '@acme/whole'; // whole = whole.
",
        ),
        (
            "packages/whole/package.json",
            r#"{ "name": "@acme/whole", "main": "a.ts" }"#,
        ),
        ("packages/whole/a.ts", "export const whole = 1;\n"),
    ]);
    // Nuxt generates configuration at startup. `@/lib` is an alias, not a package name.
    links(&[
        LIB,
        (
            "tsconfig.json",
            r#"{ "files": [], "references": [{ "path": "./.nuxt/tsconfig.app.json" }] }"#,
        ),
        ("a.ts", "import { Item } from 'app/lib'; // Item = ?\n"),
        ("tools/tsconfig.json", "{}"),
        (
            "tools/a.ts",
            "\
import { Item } from 'app/lib'; // Item = -
import { list } from '@/lib'; // list = ?
",
        ),
    ]);
    // Only files that could use a package need its manifest.
    links(&[
        ("package.json", r#"{ "workspaces": ["packages/*"] }"#),
        ("samples/half/package.json", r#"{ "name": "ha "#),
        (
            "packages/app/a.ts",
            "import { other } from 'other'; // other = -\n",
        ),
    ]);
}

#[test]
fn method_string_arguments_need_a_declared_receiver_key() {
    links(&[
        (
            "emitter.ts",
            "\
export declare class Emitter<M> {
  emit<K extends keyof M & string>(key: K, payload?: M[K]): void;
  route(label: string, key: keyof M): void;
  log<K>(key: K): void;
  unrelated<K extends keyof Other>(key: K): void;
  maybe<K extends keyof M | string>(key: K): void;
  both<K extends keyof M & keyof Other>(key: K): void;
  overloaded(key: keyof M): void;
  overloaded(label: string): void;
}
interface Other { 'package-exported': number }
",
        ),
        (
            "service.ts",
            "\
import { Emitter } from './emitter';
export interface EventMap {}
export class Service extends Emitter<EventMap> {}
",
        ),
        ("index.ts", "export { Service, type EventMap } from './service';"),
        (
            "relay.ts",
            "\
type Base = { ping: string };
export type Relay = Base & { 'package-exported': { count: number } };
",
        ),
        (
            "events.ts",
            "\
import type { Relay } from './relay';
import type {} from './index';
declare module './index' { interface EventMap extends Relay {} }
",
        ),
        (
            "use.ts",
            "\
import './events';
import { Service } from './index';
import { Emitter } from './emitter';
class Consumer {
  constructor(private readonly events: Service) {}
  run() {
    this.events.emit('package-exported', { count: 1 }); // package-exported = Relay#package-exported.
    this.events.emit('ping', 'package-exported'); // ping = Base#ping., package-exported = nothing
    this.events.route('package-exported', 'ping'); // package-exported = nothing, ping = Base#ping.
    this.events.route(...labels, 'ping'); // ping = nothing
    this.events.log('package-exported'); // package-exported = nothing
    this.events.unrelated('package-exported'); // package-exported = nothing
    this.events.maybe('package-exported'); // package-exported = nothing
    this.events.both('package-exported'); // package-exported = nothing
    this.events.overloaded('package-exported'); // package-exported = nothing
    this.events.emit('missing'); // missing = nothing
  }
}
interface Other { 'package-exported': string }
declare const labels: [string], indexed: Emitter<{ [name: string]: number }>;
declare const other: Emitter<Other>, either: Service | Emitter<Other>, loose: Emitter<any>;
other.emit('package-exported'); // package-exported = Other#package-exported.
either.emit('package-exported'); // package-exported = nothing
loose.emit('package-exported'); // package-exported = nothing
indexed.emit('package-exported'); // package-exported = nothing
",
        ),
    ]);
}

#[test]
fn pick_string_keys_refer_to_the_selected_type() {
    links(&[
        (
            "entities/person.ts",
            "export class Person { id!: number; firstName!: string; lastName!: string }\n",
        ),
        (
            "repositories/person.repository.ts",
            "\
import type { Person } from '../entities/person';
interface Other { firstName: number; otherOnly: string }
declare class PersonRepository {
  get(): Promise<Pick<Person, 'id' | 'firstName' | 'lastName'>>; // firstName = Person#firstName., id = Person#id., lastName = Person#lastName.
}
type One = Pick<Other, ('firstName')>; // firstName = Other#firstName.
type Missing = Pick<Person, 'otherOnly' | 'notDeclared'>; // otherOnly = ?, notDeclared = ?
type Unclear = Pick<any, 'firstName'>; // firstName = ?
type Index = Pick<Record<string, number>, 'firstName'>; // firstName = ?
type Nested = Pick<Person, Extract<keyof Person, 'firstName'>>; // firstName = nothing
type Label = 'firstName'; // firstName = nothing
const text = 'firstName'; // firstName = nothing
",
        ),
        (
            "custom.ts",
            "\
import type { Person } from './entities/person';
type Label = Pick<Person, 'firstName'>; // firstName = nothing
export type Pick<T, K> = K;
",
        ),
        (
            "imported.ts",
            "\
import type { Person } from './entities/person';
import type { Pick } from './custom';
type Label = Pick<Person, 'firstName'>; // firstName = nothing
",
        ),
    ]);
}

#[test]
fn types_about_types_are_not_guessed() {
    links(&[(
        "a.ts",
        "\
import { Gone, Lost } from './gone'; // Gone = ?
interface A { kind: 'a'; id: number; at: number }
interface B { kind: 'b'; id: number; to: number }
interface Odd { kind: Gone['kind']; id: number }
type Rest<T, U> = { [K in keyof T as K extends keyof U ? never : K]: T[K] };
type Both<T, U> = keyof T & keyof U extends never ? T & U : Rest<T, U> & { [K in keyof U]: U[K] };
declare const over: Both<A, { id: B }>, apart: Both<A, { more: B }>, open: Both<A, Gone>;
over.id.to; // id = over.id., to = B#to.
over.at; // at = A#at.
apart.more.to; // to = B#to.
open.id; // id = ?
declare function pick<M extends { [K in keyof A]?: true }>(mask: M): M;
const mask = pick({ id: true });
mask.id; // id = mask.id.
declare function change<T extends A | B>(one: T, by: Partial<T>): T;
declare const some: A | B, odd: A | B | Odd, part: Exclude<Gone, Lost>;
const own = { ...some, id: 1 };
change(own, { id: 2 }); // id = own.id.
if (odd.kind === 'a') odd.id; // id = A#id.
const given = change(part, { id: 4 }); // id = given.id. & ?
declare function make<T extends Gone>(one: T): A;
declare function make<T extends A | B>(one: T): B;
make(some).id; // id = ?
",
    )]);
}

#[test]
fn a_test_that_nobody_knows_could_say_anything() {
    links(&[(
        "a.ts",
        "\
import { isA, assertA, Gone } from './gone'; // isA = ?
interface A { kind: 'a'; id: number }
interface B { kind: 'b'; id: number }
declare const one: A | B, all: (A | B)[], check: (one: any, other: any) => one is Gone;
one.id; // id = A#id. & B#id.
if (isA(one)) one.id; // id = ?
if (!isA(one)) one.id; // id = ?
if (check(one, 1)) one.id; // id = ?
if (one.kind === isA.kind) one.id; // id = ?
all.filter((each) => isA(each))[0].id; // id = ?
export function f(other: A | B, register) {
  register(other);
  other.id; // id = A#id. & B#id.
  assertA(!register);
  other.id; // id = A#id. & B#id.
  assertA(other);
  other.id; // id = ?
}
// Which signature is called is not known, and one of them says what `far` is.
declare function guard(one: A): (one: any) => one is B;
declare function guard(one: Gone): (one: any) => boolean;
declare const far: import('installed').Far;
const isFar = guard(isA);
if (isFar(far)) far.id; // id = ?
",
    )]);
}

#[test]
fn declarations_say_what_they_implement() {
    let texts = texts(&[
        LIB,
        (
            "a.ts",
            "\
import { Base, Shape } from './src/lib';
export interface Solid extends Shape { volume(): number }
export class Cube extends Base implements Solid { area() { return 6 } volume() { return 1 } }
",
        ),
    ]);
    let run = check::run(&TypeScript, &texts, None);
    let document = &run.documents["a.ts"];
    let short = |number: u32| {
        let symbol = &document.symbols[number as usize];
        symbol
            .rsplit_once('/')
            .map_or("", |(_, name)| name)
            .to_owned()
    };
    let all = document.declarations.iter();
    let all = all.filter(|one| !one.implements.is_empty()).map(|one| {
        let mut of = one
            .implements
            .iter()
            .map(|one| short(*one))
            .collect::<Vec<_>>();
        of.sort();
        format!("{} of {}", short(one.symbol), of.join(" "))
    });
    let mut all = all.collect::<Vec<_>>();
    all.sort();
    let expected = [
        "Cube# of Base# Shape# Solid#",
        "Cube#area(). of Base#area(). Shape#area().",
        "Cube#volume(). of Solid#volume().",
        "Solid# of Shape#",
    ];
    assert_eq!(all, expected);
}

#[test]
fn an_edit_resolves_only_what_it_changes() {
    let mut texts = texts(&[
        LIB,
        (
            "uses.ts",
            "import { list } from './src/lib';\nlist[0].next.id;\n",
        ),
        (
            "other.ts",
            "import { wrap } from './src/lib';\nwrap(1).value;\n",
        ),
        ("alone.ts", "export const alone = 1;\n"),
    ]);
    let first = check::run(&TypeScript, &texts, None);
    assert_eq!((first.summary.read, first.summary.resolved), (4, 4));

    let lib = texts.get_mut("src/lib.ts").expect("it is there");
    *lib = lib.replace("return 1", "return 1 + 1");
    let body = check::run(&TypeScript, &texts, Some(&first));
    assert_eq!((body.summary.read, body.summary.resolved), (1, 1));

    let lib = texts.get_mut("src/lib.ts").expect("it is there");
    *lib = lib.replace("next: Item }", "next: Item; more: 1 }");
    let member = check::run(&TypeScript, &texts, Some(&body));
    assert_eq!((member.summary.read, member.summary.resolved), (1, 2));
}

/// Exponential generic expansion must stop at the budget and report the file unfinished.
#[test]
fn a_file_that_asks_for_too_much_is_left_open() {
    let mut code = "interface A0<T> { x: T }\n".to_owned();
    for at in 0..200 {
        let next = at + 1;
        code += &format!("interface A{next}<T> extends A{at}<[T, T]>, A{at}<T[]> {{}}\n");
    }
    code += "declare const last: A200<1>;\nlast.gone;\n";
    let texts = texts(&[
        ("a.ts", &code),
        LIB,
        ("b.ts", "import { list } from './src/lib';\nlist[0].id;\n"),
    ]);
    let run = check::run(&TypeScript, &texts, None);
    assert_eq!(run.summary.unfinished, 1);
    let line = code.lines().count() - 1;
    assert_eq!(
        said(&run, "a.ts", line, 5),
        BTreeSet::from(["?".to_owned()])
    );
    assert_eq!(
        said(&run, "b.ts", 1, 8),
        BTreeSet::from(["Item#id.".to_owned()])
    );
}

#[test]
fn an_addition_to_the_platform_does_not_hide_what_it_has() {
    links(&[
        (
            "added.d.ts",
            "interface Blob { name?: string; handle?: Handle }\ninterface Handle { id: number }\n\
             interface Error { code?: Handle }\n",
        ),
        (
            "a.ts",
            "\
export function f(blob: Blob, file: File, error: Error, other: NodeJS.ErrnoException) {
  blob.name; // name = Blob#name.
  file.name; // name = ?
  blob.handle!.id; // handle = Blob#handle., id = Handle#id.
  error.code!.id; // code = Error#code., id = Handle#id.
  other.code; // code = -
}
new Blob(); new File([], ''); // Blob = Blob#, File = -
const length = 1;
Array.from({ length }); // from = -, length = length.
",
        ),
    ]);
}

#[test]
fn additions_count_where_the_settings_include_them() {
    links(&[
        ("tsconfig.json", r#"{ "include": ["app"] }"#),
        ("tools/tsconfig.json", r#"{ "include": ["."] }"#),
        (
            "tools/a.ts",
            "declare global { interface Window { tool: 1 } interface Own { tool: 1 } }\n\
             window.tool; // tool = global/Window#tool.\nexport {};\n",
        ),
        (
            "app/a.ts",
            "declare const own: Own, other: Window; // Own = global/Own#, Window = -\n\
             own.tool; // tool = global/Own#tool.\nother.tool; // tool = ?\nexport {};\n",
        ),
        // Augmentation scope also applies to external modules.
        (
            "tools/b.ts",
            "import { Request } from 'express'; // Request = express/Request#\n\
             declare module 'express' { interface Request { tool: 1 } }\n\
             declare const request: Request;\nrequest.tool; // tool = express/Request#tool.\n",
        ),
        (
            "app/b.ts",
            "import { Request } from 'express'; // Request = -\n\
             declare const request: Request; // Request = -\nrequest.tool; // tool = ?\n",
        ),
        // Transitive imports also bring augmentations into scope.
        ("web/tsconfig.json", "{}"),
        (
            "web/a.ts",
            "import './b';\nimport { Request } from 'express'; // Request = express/Request#\n",
        ),
        ("web/b.ts", "import '../tools/b';\n"),
    ]);
}

#[test]
fn global_this_requires_an_unshadowed_receiver_and_a_visible_ambient_var() {
    links(&[
        ("tsconfig.base.json", r#"{"files":["./globals.d.ts"]}"#),
        (
            "globals.d.ts",
            "declare var version: string, twice: string;\n\
            declare let lexical: string; declare const fixed: string; interface Shape {}\n",
        ),
        (
            "app/tsconfig.json",
            r#"{"extends":"../tsconfig.base.json","include":["src"]}"#,
        ),
        ("app/excluded.d.ts", "declare var excluded: string;\n"),
        ("app/src/other.d.ts", "declare var twice: string;\n"),
        (
            "app/src/private.d.ts",
            "declare var hidden: string; export {};\n",
        ),
        (
            "app/src/main.ts",
            "\
export function read() {
  if (typeof globalThis.version === 'string') // version = version.
    return globalThis.version; // version = version.
}
globalThis.version = 'v'; // version = version.
globalThis.excluded; // excluded = ?
globalThis.twice; globalThis.lexical; globalThis.fixed; // twice = ?, lexical = ?, fixed = ?
globalThis.Shape; globalThis.hidden; // Shape = ?, hidden = -
function shadow(globalThis: any) { return globalThis.version } // version = ?
",
        ),
        (
            "app/src/import.ts",
            "import globalThis from 'installed';\n\
            globalThis.version; // version = ?\n",
        ),
        ("app/excluded.ts", "globalThis.version; // version = ?\n"),
        ("other/tsconfig.json", "{}"),
        ("other/index.ts", "globalThis.version; // version = ?\n"),
    ]);
}

#[test]
fn global_this_tracks_changes_to_inherited_files_and_declarations() {
    let base = "tsconfig.base.json";
    let vars = "globals.d.ts";
    let mut files = texts(&[
        (
            "app/tsconfig.json",
            r#"{"extends":"../tsconfig.base.json","include":["."]}"#,
        ),
        ("app/main.ts", "globalThis.version;\n"),
        (vars, "declare var version: string;"),
    ]);
    let mut last = None;
    for (path, text, target) in [
        (base, "{}", "?"),
        (base, r#"{"files":["globals.d.ts"]}"#, "version."),
        (vars, "declare let version: string;", "?"),
        (vars, "declare var version: string;", "version."),
        ("app/also.d.ts", "declare var version: string;", "?"),
        ("app/also.d.ts", "declare var globalThis: any;", "?"),
        ("app/also.d.ts", "", "version."),
        (base, "{}", "?"),
    ] {
        files.insert(path.into(), text.into());
        let run = check::run(&TypeScript, &files, last.as_ref());
        assert_eq!(run.summary.unfinished, 0);
        assert_eq!(
            said(&run, "app/main.ts", 0, 11),
            BTreeSet::from([target.into()])
        );
        last = Some(run);
    }
}

/// Apply the consuming project's settings even to types imported from elsewhere.
#[test]
fn a_file_sees_one_set_of_globals() {
    links(&[
        ("tools/tsconfig.json", "{}"),
        ("tools/global.d.ts", "interface Window { tool: 1 }\n"),
        (
            "tools/a.ts",
            "export declare const main: { window: Window }; // Window = Window#\n\
             main.window.tool; // tool = Window#tool.\n",
        ),
        ("app/tsconfig.json", "{}"),
        ("app/global.d.ts", "interface Window { app: 1 }\n"),
        (
            "app/a.ts",
            "import { main } from '../tools/a';\n\
             main.window.app; // app = Window#app.\n\
             main.window.tool; // tool = ?\n\
             window.app; // app = Window#app.\n",
        ),
        // `types` can name files. Unrelated malformed projects must not affect this one.
        ("half/tsconfig.json", r#"{ "include": ["#),
        (
            "web/tsconfig.json",
            r#"{ "include": ["src"], "references": [{ "path": "../half" }],
                 "compilerOptions": { "types": ["node", "./own.d.ts", "./more"] } }"#,
        ),
        ("web/own.d.ts", "interface Response { own: 1 }\n"),
        ("web/more/index.d.ts", "interface Response { more: 1 }\n"),
        ("web/other.d.ts", "interface Response { other: 1 }\n"),
        (
            "web/src/a.ts",
            "declare const response: Response; // Response = Response#\n\
             response.own; // own = Response#own.\n\
             response.more; // more = Response#more.\n",
        ),
    ]);
}

/// Include the source spelling when the open name differs from the matched text.
fn open_names(run: &Run, path: &str, text: &str) -> Vec<String> {
    let document = &run.documents[path];
    let mut names = document.occurrences.iter().map(|one| {
        assert!(!one.is_definition, "{document}");
        let symbol = &document.symbols[one.symbol as usize];
        let name = symbol.strip_prefix("frigg open typescript . ");
        let name = name.and_then(|name| name.strip_suffix('.'));
        let name = name.unwrap_or(symbol).trim_matches('`');
        let line = text.lines().nth(one.place.start_line as usize);
        let place = one.place.start_column as usize..one.place.end_column as usize;
        match &line.unwrap_or_default()[place] {
            written if written == name => name.to_owned(),
            written => format!("{name} at {written}"),
        }
    });
    let mut names = names.by_ref().collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn files_in_other_languages_can_use_every_name() {
    let project = [
        (
            "cart.ts",
            "\
export class UserCard { clear() {} }
export function total() {}
export { total as sum };
export const texts = { 'aria-label': 1, 404: 2 };
",
        ),
        ("shop/index.ts", "export { default } from './start';\n"),
        ("shop/start.ts", "export default function begin() {}\n"),
        (
            "shop/package.json",
            r#"{ "name": "@acme/shop", "main": "start.ts" }"#,
        ),
        ("shop/config.ts", "export default { open: true };\n"),
        (
            "shop/list.ts",
            "\
@Component({ templateUrl: './list.html' })
export class List { onSaveItem() {} vFocusTrap = 1; focusTrap = 2; pick() {} }
@Component({ templateUrl: 'any/item.html' })
export class Item {}
",
        ),
    ];
    let cases: &[(&str, &str, &[&str])] = &[
        // Report only the first occurrence of each project name.
        (
            "a.js",
            "import { total } from './cart';\ntotal(); total.unheard();\n",
            &["total"],
        ),
        // Vue accepts kebab-case tags for PascalCase components.
        (
            "a.vue",
            "<user-card @click=\"clear\" />",
            &["UserCard at user-card", "clear"],
        ),
        (
            "b.vue",
            "<list @save-item='1' v-focus-trap v-on:save-item='2' />",
            &[
                "List at list",
                "focusTrap at v-focus-trap",
                "onSaveItem at save-item",
                "vFocusTrap at v-focus-trap",
            ],
        ),
        ("a.mdx", "<user-card />", &[]),
        // Consumer scans include comments, strings and non-identifier property names.
        (
            "a.svelte",
            "<!-- “total” --> {t('clear')}",
            &["clear", "total"],
        ),
        (
            "a.mjs",
            "all['aria-label'] = all[404];",
            &["404", "aria-label"],
        ),
        // Include the original declaration behind an export alias.
        (
            "a.cjs",
            "const { sum } = require('./cart');",
            &["sum", "total at sum"],
        ),
        ("a.jsx", "import go from './shop';", &["begin at ./shop"]),
        ("shop/a.astro", "import go from '.';", &["begin at ."]),
        (
            "b.js",
            "import go from '@acme/shop';",
            &["begin at @acme/shop"],
        ),
        (
            "c.js",
            "import own from './shop/config.js';",
            &["default at ./shop/config.js"],
        ),
        // Unresolved module specifiers can still match a default export by basename.
        (
            "d.js",
            "import go from '@/any/start';",
            &["begin at @/any/start"],
        ),
        ("e.js", "import go from '#start';", &["begin at #start"]),
        ("f.js", "import go from 'start';", &["begin at start"]),
        ("g.js", "go('start');", &[]),
        // Only HTML referenced as an Angular template is scanned.
        (
            "shop/list.html",
            "<p (click)=\"pick()\">total</p>",
            &["pick", "total"],
        ),
        ("other/item.html", "{{ total }}", &["total"]),
        ("other/list.html", "{{ total }}", &[]),
    ];
    let others = cases.iter().map(|(path, text, _)| (*path, *text));
    let all = texts(&project.into_iter().chain(others).collect::<Vec<_>>());
    let run = check::run(&TypeScript, &all, None);
    assert_eq!(run.summary.unfinished, 0);
    for (path, text, expected) in cases {
        assert_eq!(open_names(&run, path, text), *expected, "{path}");
    }
    // Consumer scans must not change TypeScript documents.
    let alone = check::run(&TypeScript, &texts(&project), None);
    for (path, document) in &alone.documents {
        assert_eq!(&run.documents[path], document);
    }
    // Removing the last template reference turns the file back into ordinary HTML.
    let mut changed = all.clone();
    changed.insert("shop/list.ts".into(), "export let pick = 1;\n".into());
    let next = check::run(&TypeScript, &changed, Some(&run));
    assert!(next.documents["shop/list.html"].occurrences.is_empty());
    // Only consumers mentioning the new declaration require another scan.
    let mut changed = all.clone();
    changed.insert("new.ts".into(), "export const unheard = 1;\n".into());
    let next = check::run(&TypeScript, &changed, Some(&run));
    assert_eq!(open_names(&next, "a.js", cases[0].1), ["total", "unheard"]);
    assert_eq!(next.summary.resolved, 2);
}

/// Inline Angular and Vue templates in TypeScript strings.
#[test]
fn templates_can_use_every_name() {
    links(&[(
        "a.ts",
        "\
import { Component } from 'installed';
@Component({
  template: '<p (click)=\"save()\">{{ title }}</p>', // save = ?, title = ?, click = nothing
  host: { '(focus)': 'select()', role: 'unheard' }, // select = ?, focus = nothing, unheard = nothing
  inputs: ['size: cardSize'], // size = ?
})
export class UserCard { save() {} title = ''; select() {} size = 1; focus() {} }
export const page = { template: `
  <user-card /> // user-card = ?
  <p>${ page }</p> // page = page.
` + 'save unheard' }; // save = nothing, unheard = nothing
export const text = { template: { value: 'parts' } }; // parts = nothing
export const parts = { host: ['text'] }; // text = nothing
",
    )]);
}

/// Excessive alias expansion should invalidate only consumers that mention the alias.
#[test]
fn a_name_for_too_much_leaves_the_file_open() {
    let mut names = String::from("export let shown = 1;\n");
    for number in 0..25_000 {
        names += &format!("let x{number} = 1; export {{ x{number} as all }};\n");
    }
    let page = "all; unheard; shown;";
    let texts = texts(&[
        ("a.ts", &names),
        ("a.js", page),
        ("b.js", "unheard; shown;"),
    ]);
    let run = check::run(&TypeScript, &texts, None);
    assert_eq!(run.summary.unfinished, 1);
    assert_eq!(open_names(&run, "a.js", page), ["all", "shown", "unheard"]);
    assert_eq!(open_names(&run, "b.js", "unheard; shown;"), ["shown"]);
}
