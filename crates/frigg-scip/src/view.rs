//! What a file sees of the project.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::stored::hash_bytes;
use crate::{Budget, Language, Out, Written};

const SHARDS: usize = 64;

/// The answer to a question in this run.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Known {
    /// Of the question, in the order in which they were asked.
    pub number: u32,
    /// Stands for the content of the answer and what it costs.
    pub print: u64,
    pub cost: u64,
}

/// All questions that were asked in a run.
pub(crate) struct Asked<Q> {
    shards: Vec<Mutex<FxHashMap<Q, Known>>>,
    count: AtomicU32,
}

/// The project as all files see it.
pub(crate) struct Ground<'p, L: Language> {
    pub language: &'p L,
    pub project: &'p L::Project,
    pub asked: Asked<L::Question>,
}

/// The number of a question and its answer.
type Answered<'p, L> = (u32, Option<<L as Language>::Answer<'p>>);

/// What a file sees of the project. It notes every question, so that the file is resolved again
/// when an answer changes.
pub struct View<'p, L: Language> {
    ground: &'p Ground<'p, L>,
    budget: &'p Budget,
    answers: RefCell<FxHashMap<L::Question, Answered<'p, L>>>,
}

impl<Q: std::hash::Hash + Eq> Asked<Q> {
    /// `expected` is how many questions there were the last time.
    pub(crate) fn new(expected: usize) -> Self {
        let shard = || {
            let questions = FxHashMap::with_capacity_and_hasher(expected / SHARDS, FxBuildHasher);
            Mutex::new(questions)
        };
        Self {
            shards: std::iter::repeat_with(shard).take(SHARDS).collect(),
            count: AtomicU32::new(0),
        }
    }

    fn shard(&self, question: &Q) -> MutexGuard<'_, FxHashMap<Q, Known>> {
        use std::hash::BuildHasher;

        // The upper bits tell entries of the map apart.
        let shard = FxBuildHasher.hash_one(question) as usize >> 20;
        let shard = self.shards[shard % SHARDS].lock();
        shard.unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, question: &Q) -> Option<Known> {
        self.shard(question).get(question).copied()
    }

    pub(crate) fn add(&self, question: Q, print: u64, cost: u64) -> Known {
        let mut shard = self.shard(&question);
        *shard.entry(question).or_insert_with(|| Known {
            number: self.count.fetch_add(1, Ordering::Relaxed),
            print,
            cost,
        })
    }

    /// All questions, without an order.
    pub(crate) fn into_all(self) -> impl Iterator<Item = (Q, Known)> {
        self.shards.into_iter().flat_map(|shard| {
            let shard = shard.into_inner();
            shard.unwrap_or_else(PoisonError::into_inner)
        })
    }
}

impl<'p, L: Language> Ground<'p, L> {
    /// Answers a question. Returns `None` if the budget does not last.
    ///
    /// What an answer costs is part of its print. So a file that keeps its document would also have
    /// had the budget to make it again.
    fn answer(
        &self,
        question: &L::Question,
        budget: &Budget,
    ) -> Option<(Known, Option<L::Answer<'p>>)> {
        let before = budget.left();
        let known = self.asked.get(question);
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
                // Rounded, so that a little more work does not look like another answer.
                let work = (before - budget.left() + 1).next_power_of_two();
                let mut out = Out::new((budget.left() as usize).saturating_mul(16));
                work.write(&mut out);
                answer.write(&mut out);
                let Some(bytes) = out.finish() else {
                    budget.exhaust();
                    return None;
                };
                let cost = work + bytes.len() as u64 / 16;
                self.asked.add(question.clone(), hash_bytes(&bytes), cost)
            }
        };
        // The cost can come from an earlier run, whose state could say anything.
        budget.charge(before, known.cost.max(before - budget.left()));
        (!budget.is_spent()).then_some((known, answer))
    }

    /// What the answer to a question looks like now.
    pub(crate) fn print(&self, question: &L::Question, budget: &Budget) -> Option<Known> {
        match self.asked.get(question) {
            Some(known) => Some(known),
            None => self.answer(question, budget).map(|(known, _)| known),
        }
    }
}

impl<'p, L: Language> View<'p, L> {
    pub(crate) fn new(ground: &'p Ground<'p, L>, budget: &'p Budget) -> Self {
        Self {
            ground,
            budget,
            answers: RefCell::default(),
        }
    }

    /// Asks something about the project.
    ///
    /// `None` says that the project has nothing like that, or that the budget is spent. The latter
    /// needs no care, because [`Writer`](crate::Writer) leaves all names open from then on.
    pub fn ask(&self, question: L::Question) -> Option<L::Answer<'p>> {
        if !self.budget.spend(1) {
            return None;
        }
        if let Some((_, answer)) = self.answers.borrow().get(&question) {
            return answer.clone();
        }
        let (known, answer) = self.ground.answer(&question, self.budget)?;
        let entry = (known.number, answer.clone());
        self.answers.borrow_mut().insert(question, entry);
        answer
    }

    /// What the file can still do.
    pub fn budget(&self) -> &'p Budget {
        self.budget
    }

    /// The numbers of all questions of the file.
    pub(crate) fn into_asked(self) -> Vec<u32> {
        let answers = self.answers.into_inner();
        answers.into_values().map(|(number, _)| number).collect()
    }
}
