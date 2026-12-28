use huntsman_sitemap_intelligence::{live, Limits, RecordKind};
fn main() {
    let max_documents = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(10)
        .min(100);
    match live::search(max_documents, &Limits::default()) {
        Ok(results) => {
            for (source, inventory) in results {
                eprintln!(
                    "source={} sha256={} entries={}",
                    source,
                    inventory.source_sha256,
                    inventory.observations.len()
                );
                for observation in inventory.observations {
                    if observation.kind == RecordKind::Page {
                        println!("{}", observation.url);
                    }
                }
            }
        }
        Err(error) => {
            eprintln!("live sitemap search failed: {error:?}");
            std::process::exit(1);
        }
    }
}
