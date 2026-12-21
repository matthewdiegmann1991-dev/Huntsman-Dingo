#![forbid(unsafe_code)]

use crate::api::{GraphResponse, serialize_graph_json};
use ring::digest::{SHA256, digest};
use std::fmt::Write;

fn sha(data: &str) -> String {
    let mut out = String::with_capacity(64);
    for b in digest(&SHA256, data.as_bytes()).as_ref() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Each format carries the hash of the same canonical graph JSON.
/// The second return value hashes the exact exported bytes for a detached receipt.
pub fn render(graph: &GraphResponse, format: &str) -> Result<(String, String), String> {
    let json = serialize_graph_json(graph);
    let data: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let hash = sha(&json);
    let schema = "hd.graph.v1";
    let mut out = String::new();
    let case = graph.investigation_id;
    let truncated = graph.truncated;
    let synthetic = graph.is_synthetic;
    let info = format!("{schema} {hash} case={case} truncated={truncated} synthetic={synthetic}");
    match format {
        "json" => {
            out = format!(
                r#"{{"schema":"{schema}","graph_sha256":"{hash}","graph":{json}}}"#
            );
        }
        "csv" => {
            out.push_str("schema,graph_sha256,case,truncated,synthetic,type,record_json\r\n");
            let prefix = format!("{schema},{hash},{case},{truncated},{synthetic}");
            out.push_str(&format!("{prefix},graph,{{}}\r\n"));
            for group in ["nodes", "edges"] {
                for item in data[group].as_array().ok_or("invalid graph")? {
                    let row = item.to_string().replace('"', "\"\"");
                    out.push_str(&format!("{prefix},{group},\"{row}\"\r\n"));
                }
            }
        }
        "dot" => {
            out.push_str(&format!("digraph G {{\n  // {info}\n"));
            for n in &graph.nodes {
                out.push_str(&format!("  {:?} [label={:?}];\n", n.id, n.label));
            }
            for e in &graph.edges {
                out.push_str(&format!(
                    "  {:?} -> {:?} [label={:?}];\n",
                    e.source, e.target, e.relation
                ));
            }
            out.push_str("}\n");
        }
        "graphml" => {
            out.push_str("<graphml xmlns=\"http://graphml.graphdrawing.org/xmlns\">\n");
            out.push_str(
                "<key id=\"label\" for=\"all\" attr.name=\"label\" attr.type=\"string\"/>\n",
            );
            out.push_str(&format!(
                "<graph edgedefault=\"directed\"><desc>{info}</desc>\n"
            ));
            for n in &graph.nodes {
                out.push_str(&format!(
                    "<node id=\"{}\"><data key=\"label\">{}</data></node>\n",
                    xml(&n.id),
                    xml(&n.label)
                ));
            }
            for e in &graph.edges {
                out.push_str(&format!(
                    "<edge source=\"{}\" target=\"{}\"><data key=\"label\">{}</data></edge>\n",
                    xml(&e.source),
                    xml(&e.target),
                    xml(&e.relation)
                ));
            }
            out.push_str("</graph></graphml>\n");
        }
        _ => return Err("expected json, csv, graphml or dot".into()),
    }
    let receipt = sha(&out);
    Ok((out, receipt))
}

#[test]
fn export_receipts() -> Result<(), String> {
    use crate::api::GraphNode;
    let graph = GraphResponse {
        investigation_id: 1,
        is_synthetic: true,
        truncated: false,
        nodes: vec![GraphNode {
            id: "A".into(),
            kind: "fixture".into(),
            label: "<&\"".into(),
            source_tool: "test".into(),
            corroboration_count: 0,
        }],
        edges: vec![],
    };
    let expected = sha(&serialize_graph_json(&graph));
    for format in ["json", "csv", "graphml", "dot"] {
        let (body, receipt) = render(&graph, format)?;
        assert!(body.contains("hd.graph.v1"));
        assert!(body.contains(&expected));
        assert_eq!(receipt, sha(&body));
        assert_ne!(receipt, sha(&(body + "x")));
    }
    assert!(render(&graph, "graphml")?.0.contains("&lt;&amp;&quot;"));
    assert!(render(&graph, "other").is_err());
    Ok(())
}
