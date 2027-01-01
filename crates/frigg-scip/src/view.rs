//! Track the project lookups that determine whether a file's document is reusable.
//! Each view caches answers, including misses, for one file. Workers share question
//! IDs, costs and fingerprints, not the answers themselves.

use std::cell::RefCell;

use rustc_hash::FxHashMap;

use crate::asked::{Asked, Known, Packed};
use crate::stored::hash_bytes;
use crate::{Budget, Language, Out, Written};

/// Shared subtrees can expand exponentially when serialized.
const MAX_ANSWER: usize = 16 << 20;

pub(crate) struct Ground<'p, L: Language> {
    pub language: &'p L,
    pub project: &'p L::Project,
    pub asked: Asked,
}

/// Run-local question ID and cached result, including misses.
type Answered<'p, L> = (u32, Option<<L as Language>::Answer<'p>>);

/// The only source of cross-file facts during resolution. Each lookup records a
/// dependency so a changed answer invalidates the document.
pub struct View<'p, L: Language> {
    ground: &'p Ground<'p, L>,
    budget: &'p Budget,
    answers: RefCell<FxHashMap<L::Question, Answered<'p, L>>>,
    /// Temporary encodings live only until this file finishes resolving.
    scratch: RefCell<(Packed, Vec<u8>)>,
}

impl<'p, L: Language> Ground<'p, L> {
    /// Include work in the fingerprint: reusing a document must fit the same budget
    /// as resolving it again. Outer `None` signals exhaustion, inner `None` a miss.
    fn answer(
        &self,
        question: &L::Question,
        packed: &Packed,
        budget: &Budget,
        buffer: &mut Vec<u8>,
    ) -> Option<(Known, Option<L::Answer<'p>>)> {
        let before = budget.left();
        let known = self.asked.get(packed);
        if known.is_some_and(|known| known.cost > before) {
            budget.exhaust();
            return None;
        }
        let answer = budget.at_the_top(|| self.language.answer(self.project, question, budget));
        if budget.is_spent() {
            return None;
        }
        let known = match known {
            Some(known) => known,
            None => {
                // Small cost changes within a bucket need not invalidate documents.
                let work = (before - budget.left() + 1).next_power_of_two();
                let limit = (budget.left() as usize).saturating_mul(16);
                let mut out = Out::new(limit.min(MAX_ANSWER));
                out.bytes = std::mem::take(buffer);
                out.bytes.clear();
                work.write(&mut out);
                answer.write(&mut out);
                let Some(bytes) = out.finish() else {
                    budget.exhaust();
                    return None;
                };
                *buffer = bytes;
                let cost = work + buffer.len() as u64 / 16;
                self.asked.add(packed, hash_bytes(buffer), cost)
            }
        };
        // Untrusted stored costs cannot discount actual work.
        budget.charge(before, known.cost.max(before - budget.left()));
        (!budget.is_spent()).then_some((known, answer))
    }

    pub(crate) fn print(
        &self,
        question: &L::Question,
        packed: &Packed,
        budget: &Budget,
        buffer: &mut Vec<u8>,
    ) -> Option<Known> {
        self.asked.get(packed).or_else(|| {
            let (known, _) = self.answer(question, packed, budget, buffer)?;
            Some(known)
        })
    }
}

impl<'p, L: Language> View<'p, L> {
    pub(crate) fn new(ground: &'p Ground<'p, L>, budget: &'p Budget) -> Self {
        Self {
            ground,
            budget,
            answers: RefCell::default(),
            scratch: RefCell::default(),
        }
    }

    /// Records a dependency even when the lookup misses. Each call costs one step;
    /// the first call per question in this file also pays for answer work and size.
    ///
    /// `None` means a miss unless `self.budget().is_spent()`: a work or answer-size
    /// cutoff forces subsequent references open and prevents reuse of this document.
    pub fn ask(&self, question: L::Question) -> Option<L::Answer<'p>> {
        if !self.budget.spend(1) {
            return None;
        }
        if let Some((_, answer)) = self.answers.borrow().get(&question) {
            return answer.clone();
        }
        let (packed, buffer) = &mut *self.scratch.borrow_mut();
        packed.pack(&question);
        let (known, answer) = self.ground.answer(&question, packed, self.budget, buffer)?;
        let entry = (known.number, answer.clone());
        self.answers.borrow_mut().insert(question, entry);
        answer
    }

    /// Shared allowance for file resolution and project lookups.
    pub fn budget(&self) -> &'p Budget {
        self.budget
    }

    pub(crate) fn into_asked(self) -> Vec<u32> {
        let answers = self.answers.into_inner();
        answers.into_values().map(|(number, _)| number).collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::check::{Texts, run};
    use crate::{Definition, Role, Source, SymbolKind, Symbols, Target, Writer};

    /// Source text controls fact size; questions control answer cost and size.
    pub(crate) struct Greedy;

    crate::stored! {
        pub(crate) struct Facts { copies: Vec<Box<str>> }

        #[derive(Clone, PartialEq, Eq, Hash)]
        pub(crate) enum Question { Known, Depth, Work(u64), Large(u64) }
    }

    fn depth(budget: &Budget) -> u64 {
        budget.deeper(|| depth(budget) + 1).unwrap_or(0)
    }

    impl Language for Greedy {
        const NAME: &'static str = "greedy";
        const VERSION: u64 = 1;

        type Facts = Facts;
        type Project = u64;
        type Question = Question;
        type Answer<'p> = Vec<bool>;

        fn role(&self, _: &str) -> Option<Role> {
            Some(Role::Source)
        }

        fn declare(&self, _: &str, text: &str, _: &Budget) -> Option<Facts> {
            let copies = text.trim().parse().unwrap_or(0);
            Some(Facts {
                copies: vec![text.into(); copies],
            })
        }

        fn project(&self, sources: Vec<Source<Facts>>, _: &mut Symbols, _: &Budget) -> u64 {
            let known = sources.iter().filter(|source| source.facts.is_some());
            known.count() as u64
        }

        fn answer(&self, project: &u64, question: &Question, budget: &Budget) -> Option<Vec<bool>> {
            let count = match question {
                Question::Known => *project,
                Question::Depth => depth(budget),
                Question::Work(steps) => u64::from(budget.spend(*steps as usize)),
                Question::Large(count) => *count,
            };
            Some(vec![true; count as usize])
        }

        fn resolve(&self, _: &str, _: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
            let known = view.ask(Question::Known).map_or(0, |known| known.len());
            let number = Target::Local(known as u32);
            out.define(0..0, number, Definition::new("known", SymbolKind::Variable));
        }
    }

    fn with_view<T>(
        steps: u64,
        test: impl FnOnce(&Ground<'_, Greedy>, &View<'_, Greedy>) -> T,
    ) -> T {
        let ground = Ground {
            language: &Greedy,
            project: &0,
            asked: Asked::new(0),
        };
        let budget = Budget::new(steps);
        test(&ground, &View::new(&ground, &budget))
    }

    #[test]
    fn facts_that_repeat_the_text_without_end_are_not_known() {
        let texts = |text: &str| Texts::from([("a".to_owned(), text.to_owned())]);
        let known = |text: &str| run(&Greedy, &texts(text), None).documents["a"].to_string();
        assert!(known("100").starts_with("1:1-1 = local 1 "));
        assert!(known("100000").starts_with("1:1-1 = local 0 "));
    }

    #[test]
    fn an_answer_is_the_same_however_deep_the_question_is() {
        let around = with_view(10_000, |_, view| view.ask(Question::Depth));
        let inside = with_view(10_000, |_, view| {
            view.budget().deeper(|| view.ask(Question::Depth))
        });
        assert_eq!(inside, Some(around));
    }

    #[test]
    fn work_counts_whatever_the_state_says() {
        with_view(10_000, |ground, view| {
            let mut packed = Packed::default();
            for work in [6_000, 5_000] {
                packed.pack(&Question::Work(work));
                ground.asked.add(&packed, 0, 0);
            }
            assert_eq!(view.ask(Question::Work(6_000)), Some(vec![true]));
            assert_eq!(view.ask(Question::Work(5_000)), None);
            assert!(view.budget().is_spent());
        });
    }

    #[test]
    fn an_answer_that_is_too_large_ends_the_budget() {
        with_view(u64::MAX, |_, view| {
            assert!(view.ask(Question::Large(1 << 20)).is_some());
            assert!(!view.budget().is_spent());
            assert!(view.ask(Question::Large(17 << 20)).is_none());
            assert!(view.budget().is_spent());
        });
    }
}
