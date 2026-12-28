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
| `frigg-grammar-roc` | <https://github.com/faldor20/tree-sitter-roc> | 2024 Eli Dowling | MIT |
| `frigg-grammar-rust` | <https://github.com/tree-sitter/tree-sitter-rust> | 2017 Maxim Sokolov | MIT |
| `frigg-grammar-typescript` | <https://github.com/tree-sitter/tree-sitter-typescript> | 2017 Max Brunsfeld | MIT |

The scanners of the Python, Rust and TypeScript grammars are Mesquite's translations.

Frigg changed the Blood, Kotlin, PHP, Roc and Rust grammars, to read more of the code that each
language's own compiler accepts. The changes are in `grammar.js`, and for Kotlin, PHP and Roc also in
`src/scanner.rs`.

The source of the Nim grammar under MPL-2.0 is
<https://github.com/bnomei/frigg/tree/main/crates/grammars/nim>: `grammar.js` and `src/scanner.rs`
are the editable source, `src/tables.bin` is generated.

Standard library of Goose, in `crates/frigg-scip-goose/library`. Frigg reads it to find what Goose
code refers to. The commit is in the `UPSTREAM` file there:

- Goose, <https://github.com/aardappel/goose>, `stdlib`
  - Copyright Wouter van Oortmerssen
  - License: Apache-2.0

Signatures of the Rust standard library, in `crates/frigg-scip-rust/std/std.rs`. They are generated
from its published documentation, and Frigg reads them to find what Rust code refers to:

- Rust, <https://github.com/rust-lang/rust>
  - Copyright (c) The Rust Project Contributors
  - License: MIT OR Apache-2.0

Data in this package:

- `vendor-grammars/tree-sitter-blood/std.sig`, the public declarations of Blood's standard library
  - Upstream: <https://github.com/anomalyco/blood>, `api-sigs.tar.gz` of the release in the `UPSTREAM` file next to it. Upstream builds it from `std/` at the release commit and does not commit it
  - Copyright (c) 2026 Anomaly
  - License: MIT
  - Update with `vendor-grammars/tree-sitter-blood/update.sh <commit> <release>`

License texts shipped with this crate:

- `LICENSES/Apache-2.0.txt`
- `LICENSES/MIT.txt`
- `LICENSES/MPL-2.0.txt`
