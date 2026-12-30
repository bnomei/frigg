Frigg parses source code with a Rust translation of the Tree-sitter runtime and with Tree-sitter
grammars that were converted to Rust. Each is a crate of its own in this repository, and carries the
license of the work it is derived from. The `frigg` binary contains all of them.

Runtime, in `crates/syntax` and `crates/syntax-tables`:

- Tree-sitter, <https://github.com/tree-sitter/tree-sitter>, translated by Mesquite,
  <https://github.com/mesa-hills-research/mesquite>
  - Copyright (c) 2018-2024 Max Brunsfeld
  - License: MIT

Grammars, in `crates/grammars`. The commit of each is in its `UPSTREAM` file:

| Crate | Upstream | Copyright | License |
| --- | --- | --- | --- |
| `frigg-grammar-blood` | <https://github.com/anomalyco/blood>, `editors/tree-sitter` | 2026 Anomaly | MIT |
| `frigg-grammar-go` | <https://github.com/tree-sitter/tree-sitter-go> | 2014 Max Brunsfeld | MIT |
| `frigg-grammar-goose` | <https://github.com/aardappel/goose>, `tree-sitter` | Wouter van Oortmerssen | Apache-2.0 |
| `frigg-grammar-java` | <https://github.com/tree-sitter/tree-sitter-java> | 2017 Ayman Nadeem | MIT |
| `frigg-grammar-kotlin` | <https://github.com/fwcd/tree-sitter-kotlin> | 2019 fwcd | MIT |
| `frigg-grammar-lua` | <https://github.com/tree-sitter-grammars/tree-sitter-lua> | 2021 Munif Tanjim | MIT |
| `frigg-grammar-nim` | <https://github.com/alaviss/tree-sitter-nim> | 2022, 2023 Leorize | MPL-2.0 |
| `frigg-grammar-php` | <https://github.com/tree-sitter/tree-sitter-php> | 2017 Josh Vera, GitHub; 2019 Max Brunsfeld, Amaan Qureshi, Christian Frøystad, Caleb White | MIT |
| `frigg-grammar-python` | <https://github.com/tree-sitter/tree-sitter-python> | 2016 Max Brunsfeld | MIT |
| `frigg-grammar-rattle` | Frigg's extension of <https://github.com/tree-sitter/tree-sitter-rust> | 2017 Maxim Sokolov | MIT |
| `frigg-grammar-roc` | <https://github.com/faldor20/tree-sitter-roc> | 2024 Eli Dowling | MIT |
| `frigg-grammar-rust` | <https://github.com/tree-sitter/tree-sitter-rust> | 2017 Maxim Sokolov | MIT |
| `frigg-grammar-typescript` | <https://github.com/tree-sitter/tree-sitter-typescript> and <https://github.com/tree-sitter/tree-sitter-javascript> | 2017 and 2014 Max Brunsfeld | MIT |

The scanners of the Python, Rust and TypeScript grammars are Mesquite's translations.
Rattle reuses the Rust scanner outside embedded proof text. Its additional rules follow the
[Rattle language reference](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/REFERENCE.md).

Frigg changed the Blood, Go, Kotlin, PHP, Roc, Rust and TypeScript grammars, to read more of the
code that each language's own compiler accepts. The changes are in `grammar.js`, and for Blood,
Kotlin, PHP, Roc and TypeScript also in `src/scanner.rs`.

The source of the Nim grammar under MPL-2.0 is
<https://github.com/bnomei/frigg/tree/main/crates/grammars/nim>: `grammar.js` and `src/scanner.rs`
are the editable source, `src/tables.bin` is generated.

Standard library of Goose, in `crates/frigg-scip-goose/library`. Frigg reads it to find what Goose
code refers to. The commit is in the `UPSTREAM` file there:

- Goose, <https://github.com/aardappel/goose>, `stdlib`
  - Copyright Wouter van Oortmerssen
  - License: Apache-2.0

Declarations of the Go standard library, in `crates/frigg-scip-go/std/std.txt`. They are generated
from its source, and Frigg reads them to find what Go code refers to:

- Go, <https://github.com/golang/go>
  - Copyright 2009 The Go Authors
  - License: BSD-3-Clause

Declarations of the Nim standard library, in `crates/frigg-scip-nim/src/library.nim`. They are
generated from its source, and Frigg reads them to find what Nim code refers to:

- Nim, <https://github.com/nim-lang/Nim>
  - Copyright (C) 2006-2026 Andreas Rumpf and other contributors
  - License: MIT

Declarations of the types that come with Roc, in `crates/frigg-scip-roc/src/library.roc`. They are
generated from the compiler's `Builtin.roc`, and Frigg reads them to find what Roc code refers to:

- Roc, <https://github.com/roc-lang/roc>
  - Copyright © 2019 Richard Feldman and subsequent Roc authors
  - License: UPL-1.0

Signatures of the Rust standard library, in `crates/frigg-scip-rust/std/std.rs`. They are generated
from its published documentation, and Frigg reads them to find what Rust code refers to:

- Rust, <https://github.com/rust-lang/rust>
  - Copyright (c) The Rust Project Contributors
  - License: MIT OR Apache-2.0

Blood standard library signatures:

- `crates/frigg-scip-blood/std/std.sig`, the public declarations of Blood's standard library
  - Upstream: <https://github.com/anomalyco/blood>, `api-sigs.tar.gz` of the release in the `UPSTREAM` file next to it. Upstream builds it from `std/` at the release commit and does not commit it
  - Copyright (c) 2026 Anomaly
  - License: MIT
  - Update with `crates/frigg-scip-blood/std/update.sh <commit> <release>`

Rules taken from third-party source:

- `crates/cli/src/languages/blood.rs` and `crates/frigg-scip-blood/src/`
  - Frigg's own resolver for names in Blood code follows rules from the Blood compiler. No code was copied
  - Upstream: <https://github.com/anomalyco/blood> at commit `a063899b551315d6c1f7d45cb735c668f032b554`
  - `compiler/syntax/surface.blood`: the full name of a declaration
  - `compiler/resolve/names.blood`: the names that need no path, and the order in which names are looked up
  - `compiler/resolve/dots.blood` and `compiler/def.blood`: the `std` namespaces that hold the methods of built-in types
  - `compiler/resolve/literal.blood`: what a string with a tag calls
  - Copyright (c) 2026 Anomaly
  - License: MIT, with this text:

> MIT License
>
> Copyright (c) 2026 Anomaly
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

License texts shipped with this crate:

- `LICENSES/Apache-2.0.txt`
- `LICENSES/BSD-3-Clause-Go.txt`
- `LICENSES/MIT.txt`
- `LICENSES/MPL-2.0.txt`
- `LICENSES/UPL-1.0-Roc.txt`
