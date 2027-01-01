//! Resolve Blade and Livewire component tags, directive arguments and Laravel view calls.

use frigg_scip::{Key, Name, Writer};
use frigg_syntax::Node;

use crate::Php;
use crate::blade::{DIRECTIVE, Template};
use crate::body::Body;
use crate::facts::{ClassKind, Space, Visibility};
use crate::lower::{literal, literal_place};
use crate::project::{Answer, Origin, Question};
use crate::syntax::{Kind, NodeExt, Span};
use crate::templates::{SetupKind, values, view_name};
use crate::types::{Ty, class_name};
use crate::view::{Choice, ProjectView};

const COMPONENT: usize = 64;

impl<'v> ProjectView<'v, '_> {
    fn template(&self, name: &str) -> Choice<Key> {
        let question = Question::Template {
            name: view_name(name),
            from: self.path,
        };
        match self.ask(question) {
            Some(Answer::Template(key)) => Choice::One(key),
            None if !self.budget.is_spent() => Choice::Nothing,
            _ => Choice::Unclear,
        }
    }

    /// Look up a registration visible from this template or PHP file.
    pub(crate) fn setup(&self, kind: SetupKind, name: &str) -> Choice<&'v str> {
        let question = Question::Setup {
            kind,
            name: Name::of(name),
            from: self.path,
        };
        match self.ask(question) {
            Some(Answer::Text(text)) => Choice::One(text),
            None if !self.budget.is_spent() => Choice::Nothing,
            _ => Choice::Unclear,
        }
    }

    /// Only an unambiguous project class can define a component.
    fn class_of_component(&self, name: &str) -> Choice<Key> {
        match self.class(class_name(name.trim_start_matches('\\'))) {
            Choice::One(class) if class.origin != Origin::Project => Choice::Nothing,
            Choice::One(class) if !class.others.is_empty() => Choice::Unclear,
            choice => choice.map(|class| class.key),
        }
    }

    /// Try `nav.main-menu` as `Nav\MainMenu`, then as a namespace containing a component.
    fn component_in(&self, namespace: &str, name: &str, ends: &[&str]) -> Choice<Key> {
        let path = name.replace('.', "\\").replace(['-', '_'], "");
        let last = path.rsplit('\\').next().unwrap_or(&path);
        let first = format!("{namespace}\\{path}");
        let others = ends.iter().copied().chain([last]);
        let others = others.map(|end| format!("{first}\\{end}"));
        for name in std::iter::once(first.clone()).chain(others) {
            match self.class_of_component(&name) {
                Choice::Nothing => {}
                choice => return choice,
            }
        }
        Choice::Nothing
    }

    /// Prefer explicit Livewire registrations; require a unique namespace match otherwise.
    fn livewire(&self, name: &str) -> Choice<Key> {
        if !self.budget.spend(COMPONENT + name.len()) {
            return Choice::Unclear;
        }
        match self.setup(SetupKind::Livewire, name) {
            Choice::One(class) => return self.class_of_component(class),
            Choice::Unclear => return Choice::Unclear,
            Choice::Nothing => {}
        }
        let namespaces = match self.setup(SetupKind::LivewireClasses, "") {
            Choice::One(namespace) => vec![namespace.to_owned()],
            Choice::Unclear => return Choice::Unclear,
            Choice::Nothing => match self.setup(SetupKind::Classes, "") {
                // Livewire 2 used `Http\Livewire`; version 3 defaults to `Livewire`.
                Choice::One(own) => ["Livewire", "Http\\Livewire"]
                    .map(|end| format!("{own}{end}"))
                    .into(),
                _ => return Choice::Unclear,
            },
        };
        let mut found = Choice::Nothing;
        for namespace in namespaces {
            match (self.component_in(&namespace, name, &["Index"]), &found) {
                (Choice::Nothing, _) => {}
                (choice, Choice::Nothing) => found = choice,
                _ => return Choice::Unclear,
            }
        }
        found
    }

    /// Link `wire:` bindings only to public instance members of the sole Livewire
    /// component rendering this file. PHPDoc and mixin members are not exposed.
    fn wire_member(&self, owners: &[Key], space: Space, name: Name) -> Option<Key> {
        let &[of] = owners else { return None };
        let question = Question::Inherited { of, space, name };
        let Answer::Inherited(member) = self.ask(question)? else {
            return None;
        };
        let found = member.found.as_ref()?;
        let facts = &found.member.facts;
        let exposed = match space {
            Space::Method => facts.is_action(found.visibility),
            Space::Property => {
                found.visibility == Visibility::Public && !facts.is_static && !facts.is_doc
            }
            Space::Constant => false,
        };
        (exposed
            && !member.is_open
            && !found.is_unsure
            && found.origin == Origin::Project
            && matches!(found.kind, ClassKind::Class | ClassKind::Trait))
        .then_some(found.member.key)
    }

    /// Resolve `<x-name>` in Laravel class and template precedence order.
    fn component(&self, tag: &str) -> Choice<Key> {
        match self.setup(SetupKind::Component, tag) {
            Choice::One(name) => {
                let found = match self.class_of_component(name) {
                    Choice::Nothing => self.template(name),
                    choice => choice,
                };
                return match found {
                    Choice::Nothing => Choice::Unclear,
                    choice => choice,
                };
            }
            Choice::Unclear => return Choice::Unclear,
            Choice::Nothing => {}
        }
        let (prefix, name) = tag.split_once("::").unwrap_or(("", tag));
        let last = name.rsplit('.').next().unwrap_or(name);
        match self.setup(SetupKind::Classes, prefix) {
            Choice::One(namespace) => {
                // The empty prefix uses the application namespace.
                let namespace = match prefix.is_empty() {
                    true => &format!("{namespace}View\\Components"),
                    false => namespace.trim_matches('\\'),
                };
                match self.component_in(namespace, name, &[]) {
                    Choice::Nothing => {}
                    choice => return choice,
                }
            }
            Choice::Unclear => return Choice::Unclear,
            Choice::Nothing => {}
        }
        let parts = match self.setup(SetupKind::Parts, prefix) {
            Choice::One(directory) if !prefix.is_empty() => Some(format!("{directory}.{name}")),
            Choice::Unclear => return Choice::Unclear,
            _ => None,
        };
        let own = match prefix.is_empty() {
            true => format!("components.{name}"),
            false => format!("{prefix}::components.{name}"),
        };
        let last = &format!(".{last}");
        let ends = ["", ".index", last];
        for name in std::iter::once(own).chain(parts) {
            for end in ends {
                match self.template(&format!("{name}{end}")) {
                    Choice::Nothing => {}
                    choice => return choice,
                }
            }
        }
        // Registration order is dynamic. Require all matching directories to agree.
        let mut found = Choice::Nothing;
        for end in ends {
            match (self.template(&format!("<{prefix}>::{name}{end}")), &found) {
                (Choice::Nothing, _) => {}
                (choice, Choice::Nothing) => found = choice,
                (Choice::One(one), Choice::One(other)) if one == *other => {}
                _ => return Choice::Unclear,
            }
        }
        found
    }
}

/// Link tags, directive names and Livewire bindings without the PHP source map:
/// their spans already refer to the original template.
pub(crate) fn link_components(
    view: ProjectView<'_, '_>,
    source: &str,
    template: &Template,
    out: &mut Writer<'_, Php>,
) {
    for place in &template.directives {
        let name = Name::of(&source[place.clone()]);
        match view.ask(Question::Directive {
            name,
            from: view.path,
        }) {
            Some(Answer::Directive(key)) => out.refer(place.clone(), key),
            Some(Answer::Unclear) => out.open(place.clone()),
            // Unregistered names can be CSS at-rules, not PHP references.
            _ => {}
        }
    }
    for place in &template.components {
        let tag = source.get(place.clone()).unwrap_or("");
        let is_left = view.budget.spend(COMPONENT + tag.len());
        match is_left.then(|| view.component(tag)) {
            Some(Choice::One(key)) => out.refer(place.clone(), key),
            _ => out.open(place.clone()),
        }
    }
    for place in &template.livewire {
        match view.livewire(source.get(place.clone()).unwrap_or("")) {
            Choice::One(key) => out.refer(place.clone(), key),
            _ => out.open(place.clone()),
        }
    }
    if template.wire_members.is_empty() && template.dynamic_action.is_none() {
        return;
    }
    let owners = match view.ask(Question::LivewireOwners(view.path)) {
        Some(Answer::Owners(owners)) => owners,
        _ => &[],
    };
    for (space, place) in &template.wire_members {
        let name = space.name(&source[place.clone()]);
        match view.wire_member(owners, *space, name) {
            Some(key) => out.refer(place.clone(), key),
            None if *space == Space::Property && !view.is_declared(*space, name) => {
                out.outside(place.clone());
            }
            None => out.open(place.clone()),
        }
    }
    // A computed method has no literal spelling. Keep reverse results partial without
    // creating a definite reference to any of the possible declarations.
    if let Some(place) = &template.dynamic_action {
        for &owner in owners {
            if let Some(Answer::ActionNames(names)) = view.ask(Question::ActionNames(owner)) {
                for name in &*names {
                    out.open_as(place.clone(), name);
                }
            }
        }
    }
}

/// Argument positions of view names in factory calls.
fn position_in_factory(method: &str) -> Option<usize> {
    match method {
        "make" | "first" | "exists" | "composer" | "creator" | "rendereach" => Some(0),
        "renderwhen" | "renderunless" => Some(1),
        _ => None,
    }
}

impl Body<'_, '_, '_> {
    /// Return false for ordinary calls so they still undergo PHP resolution.
    pub(crate) fn directive(&mut self, function: &str, arguments: Option<Node<'_>>) -> bool {
        let Some(kind) = function.strip_prefix(DIRECTIVE) else {
            return false;
        };
        if !self.out.is_template() {
            return false;
        }
        let views: &[usize] = match kind {
            "_unknown" => {
                if let Some(arguments) = arguments {
                    self.skip(arguments);
                }
                return true;
            }
            "_props" => {
                if let Some(list) = values(arguments).next() {
                    self.props(list);
                }
                return true;
            }
            "_inject" => {
                self.inject(arguments);
                return true;
            }
            "_livewire" => {
                let value = values(arguments).next();
                let name = value.and_then(|value| literal(value, self.source));
                if let Some((value, name)) = value.zip(name).filter(|_| !self.is_dry()) {
                    match self.view.livewire(&name) {
                        Choice::One(key) => self.link(literal_place(value), key),
                        _ => self.link_open(literal_place(value)),
                    }
                }
                &[]
            }
            "_view" | "_view_first" => &[0],
            "_view_when" => &[1],
            "_view_each" => &[0, 3],
            _ => &[],
        };
        self.arguments(arguments, &[]);
        for at in views {
            self.link_views(values(arguments).nth(*at), true);
        }
        true
    }

    /// `@props(['name', 'other' => 1])` declares `$name` and `$other`.
    fn props(&mut self, list: Node<'_>) {
        for element in list.parts() {
            if !self.view.budget.spend(16) {
                return self.skip(list);
            }
            let parts = element.parts();
            let Some(name) = parts.first() else { continue };
            let mut ty = Ty::Never;
            for value in &parts[1..] {
                ty = self.expr(*value);
            }
            let text = literal(*name, self.source).unwrap_or_default();
            let is_part = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
            if text.is_empty() || !text.chars().all(is_part) {
                self.expr(*name);
                continue;
            }
            // A caller can override the default; include any type from `@var`.
            let known = self.flow.get(&text).cloned().unwrap_or(Ty::Unknown);
            let ty = known.or(ty).limited();
            self.define_variable(literal_place(*name), &text, &ty);
            self.put(&text, ty);
        }
    }

    /// `@inject('metrics', 'App\Metrics')` puts an object into `$metrics`.
    fn inject(&mut self, arguments: Option<Node<'_>>) {
        let all = values(arguments).take(2).collect::<Vec<_>>();
        let [variable, class] = all[..] else { return };
        let value = self.expr(class);
        let ty = self.object_of(&value);
        if let Some(name) = literal(class, self.source) {
            let place = literal_place(class);
            let length = name.rsplit('\\').next().map_or(0, str::len) as u32;
            let last = Span {
                start: place.end.saturating_sub(length),
                end: place.end,
            };
            self.link_class(last, class_name(name.trim_start_matches('\\')));
        }
        if let Some(name) = literal(variable, self.source) {
            self.define_variable(literal_place(variable), &name, &ty);
            self.put(&name, ty);
        }
    }

    /// Leave missing view names open only in positions known to expect a view.
    pub(crate) fn link_views(&mut self, value: Option<Node<'_>>, is_view: bool) {
        if self.is_dry() {
            return;
        }
        let mut rest = value.into_iter().collect::<Vec<_>>();
        while let Some(value) = rest.pop().filter(|_| self.view.budget.spend(4)) {
            let field = |name: &str| value.field(name);
            match value.k() {
                Kind::String | Kind::Encapsed => {
                    // Exclude wildcard patterns and format selectors such as `raw|text`.
                    let name = literal(value, self.source);
                    let Some(name) = name.filter(|name| !name.contains(['*', '|'])) else {
                        continue;
                    };
                    match self.view.template(&name) {
                        Choice::One(key) => self.link(literal_place(value), key),
                        Choice::Nothing if !is_view => {}
                        _ => self.link_open(literal_place(value)),
                    }
                }
                Kind::Parenthesized | Kind::ArrayCreation => rest.extend(value.parts()),
                // Only array values name views; keys describe their use.
                Kind::ArrayElement => rest.extend(value.parts().pop()),
                Kind::Conditional => {
                    rest.extend(field("body").into_iter().chain(field("alternative")))
                }
                Kind::Binary if value.has_token("??") => {
                    rest.extend(field("left").into_iter().chain(field("right")));
                }
                Kind::Match => {
                    let arms = field("body").into_iter().flat_map(NodeExt::parts);
                    rest.extend(arms.filter_map(|arm| arm.field("return_expression")));
                }
                _ => {}
            }
        }
    }

    pub(crate) fn view_function(&mut self, function: &str, arguments: Option<Node<'_>>) {
        if function == "view" {
            self.link_views(values(arguments).next(), true);
        }
    }

    /// Distinguish view factory calls from project methods with the same name.
    pub(crate) fn view_method(&mut self, node: Node<'_>, method: &str, is_own: bool) {
        if self.is_dry() || method.len() > 12 {
            return;
        }
        let method = method.to_ascii_lowercase();
        let value = |at| values(node.field("arguments")).nth(at);
        let is_view = match &*method {
            "view" | "markdown" | "assertviewis" => true,
            // `$table->text('notes')` is a column.
            "text" => value(0)
                .and_then(|name| literal(name, self.source))
                .is_some_and(|name| name.contains('.')),
            _ => false,
        };
        if is_view && !is_own {
            return self.link_views(value(0), false);
        }
        let Some(at) = position_in_factory(&method) else {
            return;
        };
        let object = node
            .field("object")
            .filter(|object| object.k() == Kind::FunctionCall);
        let function = object.and_then(|object| object.field("function"));
        if function.is_some_and(|function| function.text(self.source) == "view") {
            self.link_views(value(at), true);
        }
    }

    pub(crate) fn view_facade(&mut self, class: &Ty, method: &str, arguments: Option<Node<'_>>) {
        let Ty::Class((class, _)) = class else { return };
        if self.is_dry() || method.len() > 12 {
            return;
        }
        let is = |short: &str| {
            *class == class_name(short)
                || *class == class_name(&format!("Illuminate\\Support\\Facades\\{short}"))
        };
        let method = method.to_ascii_lowercase();
        let at = match &*method {
            "view" if is("Route") => Some(1),
            "view" if is("Response") => Some(0),
            "send" | "plain" if is("Mail") => Some(0),
            "include" | "aliasinclude" if is("Blade") => Some(0),
            // When the second argument is a class, the first is its alias, not a view.
            "component" if is("Blade") => values(arguments)
                .nth(1)
                .is_none_or(|name| {
                    literal(name, self.source).is_some_and(|name| !name.contains('\\'))
                })
                .then_some(0),
            method => position_in_factory(method).filter(|_| is("View")),
        };
        if let Some(at) = at {
            self.link_views(values(arguments).nth(at), true);
        }
    }

    pub(crate) fn view_content(&mut self, class: &Ty, arguments: Option<Node<'_>>) {
        let content = class_name("Illuminate\\Mail\\Mailables\\Content");
        if !matches!(class, Ty::Class((class, _)) if *class == content) || self.is_dry() {
            return;
        }
        for (position, argument) in arguments.into_iter().flat_map(NodeExt::parts).enumerate() {
            let is_view = match argument.field("name") {
                Some(name) => {
                    let name = name.text(self.source);
                    matches!(name, "view" | "html" | "text" | "markdown")
                }
                None => position < 4,
            };
            if is_view {
                self.link_views(argument.parts().pop(), true);
            }
        }
    }
}
