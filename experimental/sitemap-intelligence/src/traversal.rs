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
    max_documents: usize,
    max_queued: usize,
}
impl Planner {
    pub fn new(max_documents: usize, max_queued: usize) -> Self {
        Self {
            visited: BTreeSet::new(),
            queued: BTreeSet::new(),
            pending: VecDeque::new(),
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
    /// Registers a successfully parsed sitemap and queues its child sitemaps.
    /// Fails atomically if the declared document or queue limits would be exceeded.
    /// The caller must supply the exact URL previously returned by next().
    pub fn complete(&mut self, parent: &str, inventory: &Inventory) -> Result<usize, Error> {
        if !self.queued.contains(parent) || self.visited.contains(parent) {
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
        self.visited.insert(parent.to_owned());
        Ok(count)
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
// The queue is not fused: a caller can add another item after it becomes empty.
impl Iterator for Planner {
    type Item = String;

    fn next(&mut self) -> Option<Self::Item> {
        self.pending.pop_front()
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
        assert_eq!(p.next().as_deref(), Some("https://example.org/root.xml"));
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
        assert_eq!(p.next().as_deref(), Some("https://example.org/a.xml"));
        assert_eq!(p.next().as_deref(), Some("https://example.org/b.xml"));
    }
    #[test]
    fn empty_queue_can_resume_after_an_explicit_seed() {
        let mut p = Planner::new(2, 2);
        assert_eq!(Iterator::next(&mut p), None);
        assert_eq!(p.seed("https://example.org/root.xml".into()), Ok(true));
        assert_eq!(
            Iterator::next(&mut p).as_deref(),
            Some("https://example.org/root.xml")
        );
        assert_eq!(Iterator::next(&mut p), None);
    }

    #[test]
    fn queue_overflow_is_atomic() {
        let mut p = Planner::new(4, 2);
        assert_eq!(p.seed("https://example.org/root.xml".into()), Ok(true));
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
    fn duplicate_parent_completion_rejected() {
        let mut p = Planner::new(1, 1);
        let parent = "https://example.org/root.xml";
        assert_eq!(p.seed(parent.into()), Ok(true));
        assert_eq!(p.complete(parent, &inventory(&[])), Ok(0));
        assert_eq!(
            p.complete(parent, &inventory(&[])),
            Err(Error::InvalidParent)
        );
    }
}
