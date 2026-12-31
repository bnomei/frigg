//! SCIP symbol allocation for Lua modules, tables, fields and shared locals.

use frigg_scip::{Budget, Key, Suffix, Symbols};
use rustc_hash::FxHashMap;

use crate::facts::{EntityId, EntityKind, Expr, LocalId, NONE, Name};
use crate::project::{Project, Target};
use crate::value::{Kind, Val};

#[derive(Debug, Default)]
pub(crate) struct Keys {
    pub files: Vec<Key>,
    /// Per-file entity symbols; entry zero represents the file itself.
    entities: Vec<Vec<Option<Key>>>,
    classes: FxHashMap<Name, Key>,
    tables: FxHashMap<Val, Key>,
    fields: FxHashMap<(Val, Name), Key>,
    /// Locals exported directly or through same-named table fields.
    locals: FxHashMap<(u32, LocalId), Key>,
}

impl Keys {
    /// Returns a partial key map on budget exhaustion.
    pub(crate) fn new(project: &Project, symbols: &mut Symbols, budget: &Budget) -> Self {
        let mut out = Self::default();
        let package = symbols.package("");
        for file in &project.files {
            if !budget.spend(1 + file.facts.entities.len() + file.path.len() / 16) {
                return out;
            }
            let mut around = package;
            let mut rest = &*file.path;
            while let Some((directory, inner)) = rest.split_once('/') {
                around = symbols.share(around, Suffix::Namespace, directory);
                rest = inner;
            }
            let key = symbols.add(around, Suffix::Namespace, rest);
            out.files.push(key);
            out.add_entities(project, key, symbols);
        }
        let classes = symbols.share(package, Suffix::Namespace, "@class");
        for (id, file) in (0..).zip(&project.files) {
            let facts = &file.facts;
            let aliases = facts.aliases.iter().map(|alias| alias.name);
            for name in facts.classes.iter().map(|class| class.name).chain(aliases) {
                let add = || symbols.add(classes, Suffix::Type, project.text(name));
                out.classes.entry(name).or_insert_with(add);
            }
            if let Some(local) = facts.function_export {
                out.share_local(id, local, project, symbols);
            }
        }
        for results in &project.world.files {
            for (field, _) in &results.fields {
                let field = *field;
                if !budget.spend(1) {
                    return out;
                }
                if out.fields.contains_key(&field) {
                    continue;
                }
                // A write like `cache.result = result` need not export the local.
                // Only a proven alias can give it references outside its scope.
                let known = project.world.fields.get(&field);
                if let Some(Target::Local(file, local)) = known.and_then(|field| field.alias) {
                    out.share_local(file, local, project, symbols);
                }
                if let Some(around) = out.table(field.0, project, symbols) {
                    let suffix = match known.is_some_and(|known| known.is_function) {
                        true => Suffix::Method,
                        false => Suffix::Term,
                    };
                    let key = symbols.add(around, suffix, project.text(field.1));
                    out.fields.insert(field, key);
                }
            }
        }
        out
    }

    fn share_local(&mut self, file: u32, local: LocalId, project: &Project, symbols: &mut Symbols) {
        let facts = &project.files[file as usize].facts;
        let binding = facts.locals[local as usize];
        let around = self.around(file, binding.entity, project);
        self.locals.entry((file, local)).or_insert_with(|| {
            let suffix = match facts.assigned_function(local).is_some() {
                true => Suffix::Method,
                false => Suffix::Term,
            };
            symbols.add(around, suffix, project.text(binding.name))
        });
    }

    fn add_entities(&mut self, project: &Project, file: Key, symbols: &mut Symbols) {
        let entities = &project.files[self.entities.len()].facts.entities;
        let mut keys = vec![Some(file)];
        for entity in entities.iter().skip(1) {
            let around = keys.get(entity.parent as usize).copied().flatten();
            let suffix = match entity.kind {
                EntityKind::Function => Suffix::Method,
                EntityKind::Table => Suffix::Type,
                EntityKind::Variable => {
                    keys.push(None);
                    continue;
                }
            };
            let name = match entity.name {
                NONE => "_",
                name => project.text(name),
            };
            keys.push(Some(symbols.add(around.unwrap_or(file), suffix, name)));
        }
        self.entities.push(keys);
    }

    fn around(&self, file: u32, entity: EntityId, project: &Project) -> Key {
        let parent = project.files[file as usize].facts.entities[entity as usize].parent;
        let key = self.entities[file as usize].get(parent as usize);
        key.copied().flatten().unwrap_or(self.files[file as usize])
    }

    /// Assigns a symbol to a field owner only when its origin can be represented.
    fn table(&mut self, table: Val, project: &Project, symbols: &mut Symbols) -> Option<Key> {
        if let Some(key) = self.tables.get(&table) {
            return Some(*key);
        }
        let facts = |file: u32| &project.files[file as usize].facts;
        let entity = |file: u32, entity: EntityId| {
            let keys = &self.entities[file as usize];
            keys.get(entity as usize).copied().flatten()
        };
        let key = match table.kind() {
            Kind::Table(file, id) => entity(file, facts(file).tables[id as usize].entity)?,
            Kind::Made(file, id) => match facts(file).exprs[id as usize] {
                Expr::Call(call) => entity(file, call.entity)?,
                _ => return None,
            },
            Kind::Local(file, id) => {
                let local = facts(file).locals[id as usize];
                let around = self.around(file, local.entity, project);
                symbols.add(around, Suffix::Type, project.text(local.name))
            }
            Kind::Type(file, _) => symbols.add(self.files[file as usize], Suffix::Type, "@type"),
            Kind::Class(name) => *self.classes.get(&name)?,
            Kind::Globals(file) => symbols.share(self.files[file as usize], Suffix::Type, "_G"),
            Kind::Global(file, name) => {
                let globals = symbols.share(self.files[file as usize], Suffix::Type, "_G");
                symbols.add(globals, Suffix::Type, project.text(name))
            }
            Kind::Nested => {
                let (around, name) = project.world.nested.get(&table)?.0;
                // Each parent has a smaller encoded nesting depth, bounding recursion.
                let around = self.table(around, project, symbols)?;
                symbols.add(around, Suffix::Type, project.text(name))
            }
            Kind::Function(..) | Kind::Text | Kind::Library(_) | Kind::External => return None,
        };
        self.tables.insert(table, key);
        Some(key)
    }

    pub(crate) fn get(&self, target: Target) -> Option<Key> {
        match target {
            Target::File(file) => self.files.get(file as usize).copied(),
            Target::Local(file, local) => self.locals.get(&(file, local)).copied(),
            Target::Field(owner, name) => self.fields.get(&(owner, name)).copied(),
            Target::Class(name) => self.classes.get(&name).copied(),
        }
    }
}
