use super::*;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn render(result: &Value) -> String {
    let mut html = String::from(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none';style-src 'unsafe-inline'"><title>Manifest comparison</title>
<style>
*{box-sizing:border-box}body{margin:auto;max-width:48rem;padding:5vw 4vw;background:#f4f5ef;color:#153d35;font:1rem/1.5 system-ui}header{font-size:.78rem;letter-spacing:.13em;font-weight:bold}h1{font-size:clamp(1.6rem,5vw,2.4rem);line-height:1.12;margin:.6em 0}details{background:white;border-radius:12px;margin:12px 0;padding:0 16px 2px;box-shadow:0 1px 3px #15251820}summary{padding:16px 0;font-weight:650;cursor:pointer}b{float:right;background:#e0f1e9;padding:0 10px;border-radius:12px}details:first-of-type b{background:#ffe4cb;color:#793700}article{border-top:1px solid #dedfd9;padding:14px 0;overflow-wrap:anywhere}code{display:block;font-size:.9rem;color:#335f59;margin:5px 0}footer{font-size:.88rem;margin-top:22px}
</style><header>HUNTSMAN / OFFLINE</header><h1>Manifest comparison</h1><p>Declared SHA-256 values only. File contents were not checked.</p>"#,
    );
    for (key, title) in [
        ("artifact_conflicts", "Conflicting artifacts"),
        ("digest_matches", "Repeated digests"),
        ("records", "Input records"),
    ] {
        let Some(items) = result[key].as_array() else {
            continue;
        };
        html.push_str(&format!(
            "<details {}><summary><b>{}</b>{title}</summary>",
            if key == "artifact_conflicts" {
                "open"
            } else {
                ""
            },
            items.len()
        ));
        if items.is_empty() {
            html.push_str("<article>None</article>");
        }
        for (i, r) in items.iter().enumerate() {
            let field = |k: &str| esc(r[k].as_str().unwrap_or_default());
            html.push_str("<article>");
            match key {
                "artifact_conflicts" => {
                    html.push_str(&field("artifact"));
                    if let Some(map) = r["variants"].as_object() {
                        for (digest, rows) in map {
                            html.push_str(&format!(
                                "<code>{}</code>Rows {}",
                                esc(digest),
                                esc(&rows.to_string())
                            ));
                        }
                    }
                }
                "digest_matches" => html.push_str(&format!(
                    "<code>{}</code>Rows {}<br>Sources {}",
                    field("sha256"),
                    esc(&r["rows"].to_string()),
                    esc(&r["source_labels"].to_string())
                )),
                _ => html.push_str(&format!(
                    "Row {i} &middot; {} &middot; Source {}<code>{}</code>",
                    field("artifact"),
                    field("source"),
                    field("sha256")
                )),
            }
            html.push_str("</article>");
        }
        html.push_str("</details>");
    }
    html.push_str("<footer>Rows start at zero. Matching declarations do not establish provenance or independent corroboration.</footer></html>");
    html
}

#[test]
fn escaped() {
    assert_eq!(esc("<&>"), "&lt;&amp;&gt;");
}
#[test]
fn report_counts() -> Result<(), String> {
    let r = compare(include_bytes!("fixtures/case.json"))?;
    let html = render(&r);
    assert_eq!(html.matches("<article>").count(), 5);
    assert!(html.contains("Rows [0,1]"));
    Ok(())
}
