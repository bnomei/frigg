//! What every language has to keep to: edits, broken code, forged states and nesting.

use std::collections::BTreeSet;

use frigg_scip::check::{self, Texts};
use frigg_scip::{File, Language, Place, Role, update};
use frigg_scip_typescript::TypeScript;

fn texts(files: &[(&str, &str)]) -> Texts {
    let files = files.iter();
    let files = files.map(|(path, text)| ((*path).to_owned(), (*text).to_owned()));
    files.collect()
}

/// Two packages of a workspace, an application with `paths`, globals and JSX.
fn project() -> Texts {
    texts(&[
        (
            "package.json",
            r#"{ "name": "root", "private": true, "workspaces": ["packages/*"] }"#,
        ),
        (
            "tsconfig.json",
            r#"{ "compilerOptions": { "strict": true, "jsx": "react", "baseUrl": ".",
                "paths": { "~/*": ["app/*"] } }, "include": ["app", "types"] }"#,
        ),
        (
            "packages/shapes/package.json",
            r#"{ "name": "@acme/shapes", "exports": { ".": "./src/index.ts" } }"#,
        ),
        (
            "packages/shapes/src/index.ts",
            "export * from './circle';\nexport type { Shape as Form } from './shape';\n\
             export { default as make } from './make';\nexport * as tools from './make';\n",
        ),
        (
            "packages/shapes/src/shape.ts",
            "export interface Shape { area(): number; readonly label: Label }\n\
             export type Label = { text: string; next?: Label };\n\
             export abstract class Base implements Shape {\n  abstract area(): number;\n  \
             label = { text: 'none' } as Label;\n  \
             scale<T extends Shape>(by: T): T { return by; }\n}\n",
        ),
        (
            "packages/shapes/src/circle.ts",
            "import { Base, type Label } from './shape';\n\
             export class Circle extends Base {\n  constructor(public radius: number) { super(); }\n  \
             area() { return this.radius * 2; }\n  \
             get name(): Label { return this.label; }\n  static unit = new Circle(1);\n}\n\
             export enum Kind { Round = 'round', Flat = 'flat' }\n",
        ),
        (
            "packages/shapes/src/make.ts",
            "import { Circle } from './circle';\n\
             export default function make(radius = 1) { return new Circle(radius); }\n\
             export const all = [make(), make(2)];\n\
             export function pick(kind: 'one'): Circle;\n\
             export function pick(kind: 'all'): Circle[];\n\
             export function pick(kind: string): Circle | Circle[] { return kind ? all : all[0]; }\n",
        ),
        (
            "app/main.tsx",
            "import make, * as shapes from '@acme/shapes';\n\
             import { Circle, tools, type Form } from '@acme/shapes';\nimport { store } from '~/store';\n\
             const { radius, label: { text } } = new Circle(2);\n\
             export const names = tools.all.map(circle => circle.name.text.length + radius);\n\
             function show(form: Form | Circle | undefined) {\n  \
             if (form instanceof Circle) return form.radius;\n  return form?.label.text ?? text;\n}\n\
             export const View = (props: { form: Form }) => <Item form={props.form} on={text} />;\n\
             function Item({ form, on }: { form: Form; on: string }) { return <p>{show(form)}{on}</p>; }\n\
             store.items.push(tools.pick('one'));\nstore.first().scale(Circle.unit).area();\n\
             VERSION.major.toFixed();\nshapes.Kind.Round;\nmake;\n",
        ),
        (
            "app/store.ts",
            "import type { Circle } from '@acme/shapes';\n\
             class Store<T> {\n  items: T[] = [];\n  first(): T { return this.items[0]; }\n  \
             by<K extends keyof T>(key: K, value: T[K]) { return this.items.find(item => item[key] === value); }\n}\n\
             export const store = new Store<Circle>();\nstore.by('radius', 1)?.radius;\n\
             namespace Inner { export const value = { deep: 1 }; }\nInner.value.deep;\n\
             label: for (const item of store.items) { item.area(); continue label; }\n",
        ),
        (
            "types/global.d.ts",
            "declare const VERSION: { major: number };\ninterface Window { extra: string }\n\
             declare module 'outside' { export function call(): Window; }\n\
             declare module '*.svg' { const path: string; export default path; }\n",
        ),
        (
            "types/matchers.ts",
            "declare module 'vitest' { interface Assertion { toBeRound(): void } }\nexport {};\n",
        ),
        (
            "app/outside.ts",
            "import { call } from 'outside';\nimport { expect } from 'vitest';\n\
             import logo from './logo.svg';\n\
             call().extra;\nlogo;\nexpect(call()).toBeRound();\n",
        ),
        (
            "app/Page.vue",
            "<script setup>\nimport shapes from '../packages/shapes/src/make';\n\
             import { store } from '~/store';\nconst { Form } = store.first();\n</script>\n\
             <template><view :radius=\"1\" @to-be-round=\"shapes('all')\" /></template>\n",
        ),
        (
            "app/card.ts",
            "import { Component } from 'angular';\n\
             @Component({ templateUrl: './card.html', host: { '(click)': 'open(shown)' } })\n\
             export class Card { shown = 1; open(what: number) {} }\n\
             export default Card;\n\
             export const view = { template: '<card @open=\"shown\" />' };\n",
        ),
        (
            "app/card.html",
            "<button (click)=\"open(shown)\">{{ store.radius }}</button>\n",
        ),
        (
            "app/Card.svelte",
            "<script>import Own from '$lib/card';</script><Own shown />\n",
        ),
        (
            "app/old.js",
            "// Uses `Circle`.\nconst { make, pick } = require('@acme/shapes');\nmake(2)['radius'] = '’text’';\n",
        ),
    ])
}

/// A file that one file can learn something from, in all ways that there are.
const PARTS: &[(&str, &[&[&str]])] = &[
    (
        "tsconfig.json",
        &[&[
            r##"{ "compilerOptions": { "strict": true, "baseUrl": ".", "paths": { "~/*": ["lib/*"], "#one": ["lib/base"] } } }"##,
            r#"{ "extends": "./tsconfig.base.json" }"#,
            r#"{ "compilerOptions": { "jsx": "react-jsx", "jsxImportSource": "lib", "paths": { "~/*": ["./other/*", "./lib/*"] } } }"#,
            r#"{ "compilerOptions": { "lib": ["es5"], "types": [] }, "include": ["app"] }"#,
        ]],
    ),
    (
        "tsconfig.base.json",
        &[&[
            r#"{ "compilerOptions": { "paths": { "~/*": ["./lib/*"] } } }"#,
            r#"{ "compilerOptions": { "baseUrl": "lib" }, "files": ["app/main.tsx"] }"#,
            r#"{ "extends": "./tsconfig.json" }"#,
        ]],
    ),
    (
        "package.json",
        &[&[
            r#"{ "name": "root", "workspaces": ["packages/*"] }"#,
            r##"{ "name": "root", "imports": { "#one": "./lib/base.ts" } }"##,
            r#"{ "name": "acme" }"#,
        ]],
    ),
    (
        "packages/acme/package.json",
        &[&[
            r#"{ "name": "acme", "exports": { ".": { "types": "./src/index.ts" }, "./*": "./src/*.ts" } }"#,
            r#"{ "name": "acme", "main": "dist/index.js", "types": "src/index.ts" }"#,
            r#"{ "name": "acme" }"#,
            r#"{ "name": "other" }"#,
        ]],
    ),
    (
        "packages/acme/src/index.ts",
        &[
            &[
                "export * from './more';\n",
                "export * from '../../../lib/base';\n",
                "export * from './index';\n",
            ],
            &[
                "export interface Item { id: number; label: string }\n",
                "export class Item { id = 1; static make() { return new Item(); } }\n",
                "export type Item = { id: Item };\n",
            ],
            &[
                "export { Item as Thing };\n",
                "export { More as Thing } from './more';\n",
            ],
            &[
                "export function use<T>(value: T): T;\nexport function use(value: any) { return value; }\n",
                "export const use = (value: Item) => value.id;\n",
            ],
        ],
    ),
    (
        "packages/acme/src/more.ts",
        &[
            &[
                "export * from './index';\n",
                "import { Item } from '.';\nexport type { Item as Again };\n",
            ],
            &[
                "export interface More { more: More; id: string }\n",
                "export class More { more!: More[]; }\n",
                "export enum More { id, more }\n",
            ],
            &[
                "declare module './index' { interface Item { added: More } }\n",
                "declare global { interface Shared { added: More } }\n",
            ],
        ],
    ),
    (
        "lib/base.ts",
        &[
            &[
                "export class Base { id = 1; run() { return this; } }\n",
                "export abstract class Base { abstract run(): Base; id: string; }\n",
                "export interface Base { id: number }\n",
                "class Base { id = 1 }\n",
            ],
            &[
                "export class Child extends Base { run() { return new Child(); } }\n",
                "export class Child extends Missing { child = 1 }\n",
                "export interface Child extends Base { child: Child }\n",
            ],
            &[
                "export namespace Base { export const inner = new Base(); }\n",
                "export namespace Tools { export type Kind = Base['id']; }\n",
            ],
            &[
                "export default Base;\n",
                "export default function () { return { base: new Base() }; }\n",
                "const made = { base: 1 };\nexport default made;\n",
                "export = Base;\n",
            ],
            &[
                "export type Pick2<T, K extends keyof T> = { [P in K]: T[P] };\n",
                "export type Pick2<T, K> = T extends Base ? T : K;\n",
            ],
        ],
    ),
    (
        "lib/jsx-runtime.ts",
        &[&[
            "export namespace JSX { export interface IntrinsicElements { p: { id: string } } }\n",
            "export namespace JSX { interface Element { id: string } interface IntrinsicElements { p: Shared } }\n",
        ]],
    ),
    (
        "lib/global.d.ts",
        &[
            &[
                "interface Shared { id: number }\n",
                "declare class Shared { id: number; run(): Shared }\n",
                "type Shared = string;\n",
            ],
            &[
                "declare module 'acme' { export interface Item { id: Shared } }\n",
                "declare module '*.css' { const names: Shared; export default names; }\n",
                "declare namespace JSX { interface IntrinsicElements { p: Shared } }\n",
            ],
            &["export {};\n"],
            &[
                "declare var shared: Shared;\n",
                "declare function shared(): Shared;\n",
            ],
        ],
    ),
    (
        "other/base.ts",
        &[
            &[
                "export class Base { other = 1 }\n",
                "import '../lib/base';\n",
                "import { Two } from 'gone';\nexport let two: Two;\ntwo.two;\n",
            ],
            &[
                "export { Child } from '~/base';\n",
                "export type Child = Shared;\n",
            ],
            &["interface Shared { other: number }\n"],
        ],
    ),
    (
        "lib/tsconfig.json",
        &[&[
            "{}",
            r#"{ "include": ["base.ts"] }"#,
            r#"{ "extends": "../tsconfig.json" }"#,
        ]],
    ),
    (
        "other/tsconfig.json",
        &[&["{}", r#"{ "include": [".", "../lib/added.ts"] }"#]],
    ),
    (
        "lib/added.ts",
        &[
            &["import '../app/main';\n", "import '../other/added';\n"],
            &[
                "declare module 'gone' { interface Gone { one: Shared } }\nexport {};\n",
                "declare module './base' { interface Base { one: Shared } }\nexport {};\n",
            ],
        ],
    ),
    (
        "other/added.ts",
        &[
            &["import { Base } from './base';\n"],
            &[
                "declare module 'gone' { interface Gone { two: 2 } interface Two { two: 2 } }\nexport {};\n",
            ],
        ],
    ),
    (
        "app/Page.vue",
        &[
            &[
                "import def from '../lib/base';\n",
                "import def, { More } from '../packages/acme/src/more';\n",
                "import { Thing as Base } from 'acme';\n",
                "import def from '~/base';\nimport more from 'acme/more';\n",
            ],
            &["<two-two v-shared=\"id\" />\n", "<again .label='run' />\n"],
        ],
    ),
    (
        "app/page.html",
        &[
            &["<p (click)=\"run(id)\">{{ base }}</p>\n"],
            &["<base [more]=\"child\" />\n"],
        ],
    ),
    (
        "app/page.ts",
        &[
            &[
                "@Component({ templateUrl: './page.html' })\n",
                "@Component({ templateUrl: 'app/page.html' })\n",
                "@Component({ template: `<base (run)=\"id\">${ 1 } more </base>` })\n",
                "@Component({ host: { id: 'run()' }, inputs: ['more'] })\n",
            ],
            &["export class Page { id = 1; base = 2; more = 3 }\n"],
        ],
    ),
    (
        "app/old.js",
        &[
            &[
                "const { Again, use } = require('acme');\n",
                "module.exports = { inner: 'Tools', made: `base` };\n",
            ],
            &["// default Kind\n"],
        ],
    ),
    (
        "app/main.tsx",
        &[
            &[
                "import '../lib/added';\n",
                "import '../other/added';\n",
                "import '../other/base';\n",
            ],
            &["import { Gone, Two } from 'gone';\nlet gone: Gone & Two;\ngone.one.id; gone.two;\n"],
            &[
                "import def, { Base, Child } from '~/base';\n",
                "import * as lib from '../lib/base';\nimport { Base, Child } from '../lib/base';\n",
                "import { Base, Child } from '#one';\n",
            ],
            &[
                "import { Item, Thing, use } from 'acme';\n",
                "import { More as Item, Thing, use } from 'acme/more';\n",
                "import type { Item } from '../packages/acme/src';\n",
            ],
            &["import names from './main.css';\nnames.id;\n"],
            &["new Child().run().id;\nChild;\n", "Base.inner.run();\n"],
            &["const item = {} as Item;\nitem.added.more; item.id; item.label;\n"],
            &["use(new Base()).run().id;\n", "use(item).id;\n"],
            &["shared.id; shared().id; shared.added;\n"],
            &[
                "const thing: Thing = null!;\nthing.more.id;\nexport const view = <p id='x'>{def}</p>;\n",
            ],
            &[
                "class Own extends Base implements Shared { id = 2; run() { return super.run(); } }\nnew Own().run();\n",
            ],
            &["def.base.id; lib.default; new def().id;\nlet kind: lib.Tools.Kind;\n"],
        ],
    ),
];

#[test]
fn an_edit_leads_to_the_same_as_a_fresh_run() {
    check::edits(&TypeScript, PARTS, 20);
}

#[test]
fn code_that_only_moves_changes_nothing_elsewhere() {
    check::moves(&TypeScript, &project());
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    check::unreadable_files(&TypeScript, &project(), &[]);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&TypeScript, &project(), 30);
    check::broken_states(&TypeScript, &project(), 60);
}

/// `depth` times `open` and `close` around `inner`.
fn nested(open: &str, inner: &str, close: &str, depth: usize) -> String {
    format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
}

/// Something that contains itself in every way, and names that would be the wrong ones.
const NODE: &str = "\
interface Node { next: Node; call(of: Node): Node; list: Node[]; same<T extends Node>(of: T): T }
declare const node: Node;
declare function call(of: Node): Node;
declare function same<T>(of: T): T;
interface Other { next: string }
declare const next: Other;
";

/// The same for declarations that need another name at every level. The last line says what
/// something is at the end of them.
fn chain(name: &str, first: &str, next: &str, last: &str) {
    println!("{name}");
    for depth in [1, 3, 190, 380, 399, 400, 401, 1_000, 10_000] {
        let level = |at: usize| {
            next.replace("$0", &at.to_string())
                .replace("$1", &(at + 1).to_string())
        };
        let levels = (0..depth).map(level).collect::<String>();
        let last = last.replace("$", &depth.to_string());
        let code = format!("{NODE}{first}\n{levels}\n{last}\n");
        let line = code.lines().count() as u32 - 1;
        let run = check::run(&TypeScript, &texts(&[("a.ts", &code)]), None);
        let document = &run.documents["a.ts"];
        let mut names = document
            .occurrences
            .iter()
            .filter(|one| one.place.start_line == line);
        let end = names
            .next_back()
            .map(|one| &document.symbols[one.symbol as usize][..]);
        let is_right = end == Some("frigg typescript . . `a.ts`/Node#next.");
        assert!(
            is_right || end == Some("frigg open typescript . next."),
            "{end:?} at a depth of {depth}"
        );
        assert!(
            is_right || depth > 100,
            "nothing is known at a depth of {depth}"
        );
    }
}

fn nesting(name: &str, code: impl Fn(usize) -> String) {
    println!("{name}");
    check::nesting(&TypeScript, |depth| {
        texts(&[("a.tsx", &format!("{NODE}{}\n", code(depth)))])
    });
}

#[test]
fn values_that_are_nested_too_deep_stay_open() {
    nesting("members", |depth| nested("(", "node", ").next", depth));
    nesting("a chain", |depth| format!("node{};", ".next".repeat(depth)));
    nesting("arrays", |depth| {
        nested("[", "node.next", "]", depth) + &"[0]".repeat(depth) + ".next"
    });
    nesting("objects", |depth| {
        let value = nested("{ next:\n", "node", " }", depth);
        format!("const own =\n{value};\nown{}.next;", ".next".repeat(depth))
    });
    nesting("elements", |depth| {
        nested("<p id={node.next}>", "{node.next}", "</p>", depth)
    });
    nesting("assertions", |depth| {
        nested("(", "node", " as Node).next", depth)
    });
}

#[test]
fn calls_that_are_nested_too_deep_stay_open() {
    nesting("calls", |depth| nested("call(", "node", ").next", depth));
    nesting("inferred calls", |depth| {
        nested("same(", "node", ").next", depth)
    });
    nesting("methods", |depth| {
        nested("node.call(", "node", ").next", depth)
    });
    nesting("a chain of calls", |depth| {
        format!("node{}.next;", ".same(node)".repeat(depth))
    });
    nesting("functions", |depth| {
        format!(
            "({}){}.next;",
            nested("(() => ", "node", ")", depth),
            "()".repeat(depth)
        )
    });
}

#[test]
fn conditions_that_are_nested_too_deep_stay_open() {
    nesting("choices", |depth| {
        nested("(node ? ", "node", " : node).next", depth)
    });
    nesting("both", |depth| {
        format!("(node{}).next;", " && node.next".repeat(depth))
    });
    nesting("either", |depth| {
        format!("({}node).next;", "node.next || ".repeat(depth))
    });
    nesting("conditions", |depth| {
        nested("if (node.next) { ", "node.next;", " }", depth)
    });
    nesting("conditions in one", |depth| {
        format!("if (node.next{}) node.next;", " && node.next".repeat(depth))
    });
}

#[test]
fn declarations_that_are_nested_too_deep_stay_open() {
    nesting("blocks", |depth| {
        nested("{ const own = node; ", "own.next;", " own.next; }", depth)
    });
    nesting("function bodies", |depth| {
        nested(
            "function f(own: Node) { ",
            "own.next;",
            " own.next; }",
            depth,
        )
    });
    nesting("classes", |depth| {
        nested(
            "class A { b = class { own = node; run() { this.own.next; ",
            "",
            " } } }",
            depth,
        )
    });
    nesting("namespaces", |depth| {
        let inside = nested(
            "export namespace Deep { ",
            "\nexport const value = node;\n",
            " }",
            depth,
        );
        format!("{inside}\n{}.value.next;", vec!["Deep"; depth].join("."))
    });
    chain(
        "variables",
        "const a0 = node;",
        "const a$1 = a$0.next;\n",
        "a$.next;",
    );
    nesting("patterns", |depth| {
        format!(
            "const {} = node;\nown.next;",
            nested("{ next: ", "{ next:\nown\n}", " }", depth)
        )
    });
}

#[test]
fn types_that_are_nested_too_deep_stay_open() {
    nesting("lists", |depth| {
        let ty = format!("Node{}", "[]".repeat(depth));
        format!(
            "declare const own:\n{ty};\nown{}.next;",
            "[0]".repeat(depth)
        )
    });
    nesting("objects", |depth| {
        let ty = nested("{ next:\n", "Node", " }", depth);
        format!(
            "declare const own:\n{ty};\nown{}.next;",
            ".next".repeat(depth)
        )
    });
    nesting("arguments", |depth| {
        let ty = nested("Same<", "Node", ">", depth);
        format!("type Same<T> = T;\ndeclare const own:\n{ty};\nown.next;")
    });
    chain(
        "aliases",
        "type A0 = Node;",
        "type A$1 = A$0;\n",
        "declare const own: A$; own.next;",
    );
    chain(
        "bases",
        "interface I0 { far: Node }",
        "interface I$1 extends I$0 {}\n",
        "declare const own: I$; own.far.next;",
    );
    chain(
        "classes",
        "class C0 { far = node; static at = node }",
        "class C$1 extends C$0 {}\n",
        "new C$().far.next; C$.at.next;",
    );
    chain(
        "functions that return others",
        "function f0() { return node; }",
        "function f$1() { return f$0(); }\n",
        "f$().next;",
    );
    nesting("conditions", |depth| {
        let ty = nested("(Node extends Node ? ", "Node", " : Other)", depth);
        format!("declare const own:\n{ty};\nown.next;")
    });
    nesting("keys", |depth| {
        let ty = nested("", "Node", "['next']", depth);
        format!("declare const own:\n{ty};\nown.next;")
    });
    nesting("unions", |depth| {
        format!(
            "declare const own:\nundefined{};\nown!.next;",
            " | Node".repeat(depth)
        )
    });
    nesting("functions", |depth| {
        let ty = nested("(() => ", "Node", ")", depth);
        format!("declare const own:\n{ty};\nown{}.next;", "()".repeat(depth))
    });
    nesting("names with dots", |depth| {
        let inside = nested(
            "export namespace Deep { ",
            "\nexport type Value = Node;\n",
            " }",
            depth,
        );
        let name = vec!["Deep"; depth].join(".");
        format!("{inside}\ndeclare const own:\n{name}.Value;\nown.next;")
    });
}

/// Every file passes on what the next one exports.
#[test]
fn long_ways_through_files_stay_open() {
    for depth in [1, 3, 190, 390, 400, 410, 1_500] {
        let mut all = project();
        all.clear();
        for at in 0..depth {
            let next = at + 1;
            let text = format!(
                "export * from './f{next}';\nexport {{ far }} from './f{next}';\nexport const near = 1;\n"
            );
            all.insert(format!("f{at}.ts"), text);
        }
        let text = "export const far = { wrong: 1, next: 1 };\nexport const star = { next: 1 };\n";
        all.insert(format!("f{depth}.ts"), text.into());
        let main = "import { far, star } from './f0';\nfar.next; star.next;\n";
        all.insert("main.ts".into(), main.into());
        let run = check::run(&TypeScript, &all, None);
        let main = &run.documents["main.ts"];
        let links = main
            .occurrences
            .iter()
            .map(|one| &main.symbols[one.symbol as usize][..]);
        let is_open = links.clone().any(|link| link.starts_with("frigg open "));
        let end = format!("`f{depth}.ts`/far.next.");
        assert_eq!(
            is_open,
            !links.clone().any(|link| link.ends_with(&end)),
            "{main}"
        );
        assert_eq!(is_open, depth >= 400, "{depth}: {main}");
        assert_eq!(run.summary.unfinished, 0);
    }
}

/// Every file and every setting can lack the rights to read it. Then it could say anything, so no
/// link leads elsewhere, and none is gone without a word.
#[test]
fn what_cannot_be_read_leaves_names_open() {
    let mut all = project();
    // Nobody links the names in these.
    all.retain(|path, _| TypeScript.role(path) != Some(Role::Consumer));
    let links = |unread: Option<&str>| {
        let files = all.iter().map(|(path, text)| File {
            path: path.clone(),
            bytes: text.len() as u64,
            signature: 1,
        });
        let mut links = Vec::new();
        update(
            &TypeScript,
            2,
            &files.collect::<Vec<_>>(),
            |path| (Some(path) != unread).then(|| all[path].clone()),
            None,
            |document| document,
            |path, document| {
                let document = document.expect("there was no run before");
                for one in &document.occurrences {
                    let symbol = document.symbols[one.symbol as usize].clone();
                    links.push((path.to_owned(), one.place, symbol));
                }
                Ok(())
            },
        )
        .expect("nothing here can fail");
        links
    };
    let known = links(None).into_iter().collect::<BTreeSet<_>>();
    let places = |links: &BTreeSet<(String, Place, String)>, unread: &str| {
        let others = links.iter().filter(|(path, ..)| path != unread);
        let linked = others.filter(|(_, _, symbol)| !symbol.starts_with("frigg open "));
        let places = linked.map(|(path, place, _)| (path.clone(), *place));
        places.collect::<BTreeSet<_>>()
    };
    for path in all.keys() {
        let mut open = 0;
        let links = links(Some(path)).into_iter().collect::<BTreeSet<_>>();
        let said = links.iter().map(|(path, place, _)| (path.clone(), *place));
        let said = said.collect::<BTreeSet<_>>();
        let linked = places(&known, path);
        let silent = linked.difference(&said).collect::<Vec<_>>();
        assert!(silent.is_empty(), "without {path}: {silent:?}");
        for link in links {
            let is_open = link.2.starts_with("frigg open ");
            open += usize::from(is_open);
            assert!(is_open || known.contains(&link), "without {path}: {link:?}");
        }
        // It could add to `Window`, whichever file it is.
        assert!(open > 0, "without {path}");
    }
}
