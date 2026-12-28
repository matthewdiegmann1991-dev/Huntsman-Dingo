//! Bounded, deterministic sitemap-index traversal planning.
//! This module does not fetch URLs; callers enforce network scope and robots policies.
use crate::{Inventory, RecordKind};
use std::collections::{BTreeSet, VecDeque};
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooManyDocuments,
    TooManyQueued,
    InvalidParent,
}
#[derive(Debug, Clone)]
pub struct Planner {
    visited: BTreeSet<String>,
    queued: BTreeSet<String>,
    pending: VecDeque<String>,
    in_flight: BTreeSet<String>,
    max_documents: usize,
    max_queued: usize,
}
impl Planner {
    pub fn new(max_documents: usize, max_queued: usize) -> Self {
        Self {
            visited: BTreeSet::new(),
            queued: BTreeSet::new(),
            pending: VecDeque::new(),
            in_flight: BTreeSet::new(),
            max_documents,
            max_queued,
        }
    }
    /// Adds a trusted initial sitemap URL. Never initiates a request.
    pub fn seed(&mut self, url: String) -> Result<bool, Error> {
        if self.queued.contains(&url) || self.visited.contains(&url) {
            return Ok(false);
        }
        if self.queued.len() >= self.max_queued {
            return Err(Error::TooManyQueued);
        }
        self.queued.insert(url.clone());
        self.pending.push_back(url);
        Ok(true)
    }
    pub fn lease_next(&mut self) -> Option<String> {
        let url = self.pending.pop_front()?;
        self.in_flight.insert(url.clone());
        Some(url)
    }
    /// Registers a successfully parsed sitemap and queues its child sitemaps.
    /// Fails atomically if the declared document or queue limits would be exceeded.
    /// The caller must supply the exact URL previously returned by lease_next().
    pub fn complete(&mut self, parent: &str, inventory: &Inventory) -> Result<usize, Error> {
        if !self.in_flight.contains(parent) || self.visited.contains(parent) {
            return Err(Error::InvalidParent);
        }
        if self.visited.len() >= self.max_documents {
            return Err(Error::TooManyDocuments);
        }
        let mut additions = BTreeSet::new();
        for obs in &inventory.observations {
            if obs.kind == RecordKind::ChildSitemap
                && !self.queued.contains(&obs.url)
                && !self.visited.contains(&obs.url)
            {
                additions.insert(obs.url.clone());
            }
        }
        if additions.len() > self.max_queued.saturating_sub(self.queued.len()) {
            return Err(Error::TooManyQueued);
        }
        let count = additions.len();
        for url in additions {
            self.queued.insert(url.clone());
            self.pending.push_back(url);
        }
        self.in_flight.remove(parent);
        self.visited.insert(parent.to_owned());
        Ok(count)
    }
    /// Return a failed lease to the queue without losing the advertised URL.
    pub fn retry(&mut self, url: &str) -> Result<(), Error> {
        if !self.in_flight.remove(url) {
            return Err(Error::InvalidParent);
        }
        self.pending.push_back(url.to_owned());
        Ok(())
    }
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }
    pub fn completed(&self) -> usize {
        self.visited.len()
    }
    pub fn queued_total(&self) -> usize {
        self.queued.len()
    }
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse, Limits};
    fn inventory(urls: &[&str]) -> Inventory {
        let body = format!(
            "<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">{}</sitemapindex>",
            urls.iter()
                .map(|url| format!("<sitemap><loc>{url}</loc></sitemap>"))
                .collect::<String>()
        );
        parse(
            "https://example.org/root.xml",
            body.as_bytes(),
            &Limits::default(),
        )
        .expect("fixture")
    }
    #[test]
    fn deduplicates_cycles_and_sorts_children() {
        let mut p = Planner::new(3, 3);
        assert_eq!(p.seed("https://example.org/root.xml".into()), Ok(true));
        assert_eq!(
            p.lease_next().as_deref(),
            Some("https://example.org/root.xml")
        );
        assert_eq!(
            p.complete(
                "https://example.org/root.xml",
                &inventory(&[
                    "https://example.org/b.xml",
                    "https://example.org/a.xml",
                    "https://example.org/root.xml"
                ])
            ),
            Ok(2)
        );
        assert_eq!(p.lease_next().as_deref(), Some("https://example.org/a.xml"));
        assert_eq!(p.lease_next().as_deref(), Some("https://example.org/b.xml"));
    }
    #[test]
    fn empty_queue_can_resume_after_an_explicit_seed() {
        let mut p = Planner::new(2, 2);
        assert_eq!(p.lease_next(), None);
        let parent = "https://example.org/root.xml";
        assert_eq!(p.seed(parent.into()), Ok(true));
        assert_eq!(p.lease_next().as_deref(), Some(parent));
        assert_eq!(p.lease_next(), None);
        assert_eq!(p.complete(parent, &inventory(&[])), Ok(0));
        assert_eq!(p.in_flight(), 0);
        assert_eq!(p.completed(), 1);
    }
    #[test]
    fn queue_overflow_is_atomic() {
        let mut p = Planner::new(4, 2);
        assert_eq!(p.seed("https://example.org/root.xml".into()), Ok(true));
        assert_eq!(
            p.lease_next().as_deref(),
            Some("https://example.org/root.xml")
        );
        assert_eq!(
            p.complete(
                "https://example.org/root.xml",
                &inventory(&["https://example.org/a.xml", "https://example.org/b.xml"])
            ),
            Err(Error::TooManyQueued)
        );
        assert_eq!(p.queued_total(), 1);
        assert_eq!(p.completed(), 0);
    }
    #[test]
    fn failed_fetch_can_be_retried() {
        let mut p = Planner::new(2, 2);
        let parent = "https://example.org/root.xml";
        assert_eq!(p.seed(parent.into()), Ok(true));
        assert_eq!(p.lease_next().as_deref(), Some(parent));
        assert_eq!(p.in_flight(), 1);
        assert_eq!(p.retry(parent), Ok(()));
        assert_eq!(p.in_flight(), 0);
        assert_eq!(p.lease_next().as_deref(), Some(parent));
        assert_eq!(p.complete(parent, &inventory(&[])), Ok(0));
        assert_eq!(p.completed(), 1);
    }
    #[test]
    fn cannot_complete_unleased_parent() {
        let mut p = Planner::new(2, 2);
        let parent = "https://example.org/root.xml";
        assert_eq!(p.seed(parent.into()), Ok(true));
        assert_eq!(
            p.complete(parent, &inventory(&[])),
            Err(Error::InvalidParent)
        );
        assert_eq!(p.pending(), 1);
    }
    #[test]
    fn duplicate_parent_completion_rejected() {
        let mut p = Planner::new(1, 1);
        let parent = "https://example.org/root.xml";
        assert_eq!(p.seed(parent.into()), Ok(true));
        assert_eq!(p.lease_next().as_deref(), Some(parent));
        assert_eq!(p.complete(parent, &inventory(&[])), Ok(0));
        assert_eq!(
            p.complete(parent, &inventory(&[])),
            Err(Error::InvalidParent)
        );
    }
    /// Deterministic state-machine exploration over 1,024 distinct starting seeds.
    /// Every operation checks accounting invariants and never performs network I/O.
    #[test]
    fn seeded_state_machine_regression() {
        for seed in 0_u64..1024 {
            let mut state = seed ^ 0x9e3779b97f4a7c15;
            let mut draw = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            let capacity = (draw() % 9 + 1) as usize;
            let max_documents = (draw() % 9 + 1) as usize;
            let mut planner = Planner::new(max_documents, capacity);
            let mut leased = BTreeSet::new();
            let mut completed = BTreeSet::new();
            for _ in 0..128 {
                let action = draw() % 5;
                let url = format!("https://example.org/{}.xml", draw() % 16);
                match action {
                    0 => {
                        let _ = planner.seed(url);
                    }
                    1 => {
                        if let Some(url) = planner.lease_next() {
                            assert!(leased.insert(url), "duplicate lease, seed={seed}");
                        }
                    }
                    2 => {
                        if let Some(url) = leased.iter().next().cloned() {
                            let children = [
                                format!("https://example.org/{}.xml", draw() % 16),
                                format!("https://example.org/{}.xml", draw() % 16),
                            ];
                            let refs: Vec<&str> = children.iter().map(String::as_str).collect();
                            if planner.complete(&url, &inventory(&refs)).is_ok() {
                                leased.remove(&url);
                                assert!(completed.insert(url), "duplicate completion, seed={seed}");
                            }
                        }
                    }
                    3 => {
                        if let Some(url) = leased.iter().next().cloned() {
                            assert_eq!(planner.retry(&url), Ok(()), "seed={seed}");
                            leased.remove(&url);
                        }
                    }
                    _ => {
                        if leased.remove(&url) {
                            assert_eq!(planner.retry(&url), Ok(()), "seed={seed}");
                        } else {
                            assert_eq!(
                                planner.retry(&url),
                                Err(Error::InvalidParent),
                                "seed={seed}"
                            );
                        }
                    }
                }
                assert_eq!(planner.in_flight(), leased.len(), "seed={seed}");
                assert_eq!(planner.completed(), completed.len(), "seed={seed}");
                assert!(planner.completed() <= max_documents, "seed={seed}");
                assert!(planner.queued_total() <= capacity, "seed={seed}");
                assert!(
                    planner.pending() + planner.in_flight() + planner.completed()
                        == planner.queued_total(),
                    "accounting mismatch, seed={seed}"
                );
            }
        }
    }
}
