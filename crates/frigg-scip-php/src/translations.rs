//! Source navigation for Laravel translation helpers and returned language arrays.

use crate::blade::{Template, is_template};
use crate::lower::{literal, literal_place};
use crate::syntax::{Kind, NodeExt, parse};
use crate::templates::values;

/// The key supplied to a recognized Laravel translation helper or Blade `@lang` directive.
#[derive(Debug, PartialEq, Eq)]
pub enum TranslationKey {
    /// A string literal without its quotes, with escaped backslashes collapsed.
    Literal(String),
    /// The key cannot be extracted, including concatenations, interpolated strings
    /// and literals beyond the resolver's length limit.
    Dynamic,
}

/// Classify the key at a byte offset in the original PHP or Blade source.
/// `__`, `trans`, `trans_choice` and `Lang::get` match on the callee or first argument.
/// For `@lang` in `.blade.php` files, only the first argument matches.
/// Returns `None` outside those spans, not [`TranslationKey::Dynamic`].
pub fn translation_key_at(path: &str, source: &str, offset: usize) -> Option<TranslationKey> {
    let template = is_template(path).then(|| Template::read(source));
    let text = template.as_ref().map_or(source, |t| t.code.text.as_str());
    let tree = parse(text)?;
    tree.root_node().descendants().find_map(|call| {
        match call.k() {
            Kind::FunctionCall => match call.field("function")?.text(text).trim_start_matches('\\')
            {
                "__" | "trans" | "trans_choice" => {}
                "__blade_lang" if template.is_some() => {}
                _ => return None,
            },
            Kind::ScopedCall
                if call.field("scope")?.text(text).trim_start_matches('\\') == "Lang"
                    && call.field("name")?.text(text) == "get" => {}
            _ => return None,
        }
        let args = call.field("arguments")?;
        let first = values(Some(args)).next()?;
        let contains = |range: std::ops::Range<usize>| match &template {
            Some(t) => t
                .code
                .map
                .place(&range)
                .is_some_and(|place| place.contains(&offset)),
            None => range.contains(&offset),
        };
        (contains(first.byte_range()) || contains(call.start_byte()..args.start_byte())).then(
            || {
                literal(first, text).map_or(TranslationKey::Dynamic, |key| {
                    TranslationKey::Literal(key.into_owned())
                })
            },
        )
    })
}

/// Find literal keys in arrays returned at the top level of a PHP language file.
/// `item` omits the filename, e.g. `custom.email.required` in `validation.php`.
/// Byte offsets point just inside the opening quote of the matching key,
/// whether the path appears as one dotted string or as nested keys.
pub fn translation_definition_offsets(source: &str, item: &str) -> Vec<usize> {
    let Some(tree) = parse(source) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    let mut arrays = Vec::new();
    for statement in tree.root_node().named_children() {
        if statement.k() == Kind::Return
            && let Some(array) = statement.part(Kind::ArrayCreation)
        {
            arrays.push((array, item));
        }
    }
    while let Some((array, rest)) = arrays.pop() {
        for entry in array
            .named_children()
            .filter(|node| node.k() == Kind::ArrayElement)
        {
            let parts = entry.parts();
            let [key, value] = parts[..] else { continue };
            let Some(name) = literal(key, source) else {
                continue;
            };
            if name == rest {
                matches.push(literal_place(key).start as usize);
            } else if value.k() == Kind::ArrayCreation
                && let Some((head, tail)) = rest.split_once('.')
                && name == head
            {
                arrays.push((value, tail));
            }
        }
    }
    matches
}
