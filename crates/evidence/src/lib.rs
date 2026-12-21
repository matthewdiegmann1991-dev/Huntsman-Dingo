#![forbid(unsafe_code)]

use ring::digest::{Context, SHA256, digest};

pub struct Raw;
pub struct Normalized;
pub struct Verified;
pub struct Sealed;

pub struct Record<S> {
    raw: [u8; 32],
    body: [u8; 32],
    seal: [u8; 32],
    state: std::marker::PhantomData<S>,
}

fn hash(data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(digest(&SHA256, data).as_ref());
    out
}

impl<S> Record<S> {
    fn advance<T>(self) -> Record<T> {
        Record {
            raw: self.raw,
            body: self.body,
            seal: self.seal,
            state: std::marker::PhantomData,
        }
    }
}

impl Record<Raw> {
    pub fn new(input: &[u8]) -> Self {
        Self {
            raw: hash(input),
            body: [0; 32],
            seal: [0; 32],
            state: std::marker::PhantomData,
        }
    }

    pub fn normalize(mut self, json: &str) -> Option<Record<Normalized>> {
        let value = serde_json::from_str::<serde_json::Value>(json).ok()?;
        value.as_object()?;
        self.body = hash(json.as_bytes());
        Some(self.advance())
    }
}

impl Record<Normalized> {
    pub fn verify(self, persisted: &str) -> Option<Record<Verified>> {
        (hash(persisted.as_bytes()) == self.body).then(|| self.advance())
    }
}

impl Record<Verified> {
    pub fn seal(mut self, metadata: &[u8]) -> Record<Sealed> {
        let mut ctx = Context::new(&SHA256);
        ctx.update(b"hd/incident/v1\0");
        ctx.update(&self.raw);
        ctx.update(&self.body);
        ctx.update(metadata);
        self.seal.copy_from_slice(ctx.finish().as_ref());
        self.advance()
    }
}

impl Record<Sealed> {
    pub fn matches(raw: [u8; 32], body: &[u8], seal: &[u8], json: &str, metadata: &[u8]) -> bool {
        let record = Record::<Verified> {
            raw,
            body: hash(json.as_bytes()),
            seal: [0; 32],
            state: std::marker::PhantomData,
        }
        .seal(metadata);
        record.body == body && record.seal == seal
    }

    pub fn hashes(&self) -> (&[u8], &[u8], &[u8]) {
        (&self.raw, &self.body, &self.seal)
    }
}

#[test]
fn reject_changed_storage() {
    assert!(Record::new(b"input").normalize("[]").is_none());
    let check = Record::new(b"input")
        .normalize("{}")
        .and_then(|row| row.verify("{\"changed\":true}"));
    assert!(check.is_none());
}
