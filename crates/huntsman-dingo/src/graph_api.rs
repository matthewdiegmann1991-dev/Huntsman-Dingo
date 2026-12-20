use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_MAX_NODES: usize = 128;
pub const HARD_MAX_NODES: usize = 256;
pub const DEFAULT_MAX_EDGES: usize = 256;
pub const HARD_MAX_EDGES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub source_tool: String,
    pub corroboration_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub relation: String,
    pub source_origin: String,
    pub source_host: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphResponse {
    pub investigation_id: u64,
    pub is_synthetic: bool,
    pub truncated: bool,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Clone)]
pub struct InvestigationRecord {
    pub id: u64,
    pub is_synthetic: bool,
    pub raw_nodes: Vec<(String, String, String, String)>,
    pub raw_edges: Vec<(String, String, String, String, String, String)>,
}

#[derive(Debug, Clone, Copy)]
pub struct GraphQuery {
    pub investigation_id: u64,
    pub max_nodes: Option<usize>,
    pub max_edges: Option<usize>,
    pub include_synthetic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    NotFound(u64),
    SyntheticExcluded(u64),
}

pub fn clamp_limit(requested: Option<usize>, default_cap: usize, hard_cap: usize) -> usize {
    requested.unwrap_or(default_cap).clamp(1, hard_cap)
}

pub fn default_store() -> BTreeMap<u64, InvestigationRecord> {
    let mut store = BTreeMap::new();
    let fixture_nodes = (0..4)
        .map(|i| {
            (
                format!("ent:fixture:{i}"),
                "domain".to_string(),
                format!("fixture-{i}.invalid"),
                "huntsman-dingo".to_string(),
            )
        })
        .collect();
    let fixture_edges = vec![(
        "edge:f1".to_string(),
        "ent:fixture:0".to_string(),
        "ent:fixture:1".to_string(),
        "resolves_to".to_string(),
        "fixture".to_string(),
        "local".to_string(),
    )];
    store.insert(
        1,
        InvestigationRecord {
            id: 1,
            is_synthetic: true,
            raw_nodes: fixture_nodes,
            raw_edges: fixture_edges,
        },
    );
    store
}

pub fn parse_graph_query(raw: &str) -> GraphQuery {
    let mut investigation_id = 1_u64;
    let mut max_nodes = None;
    let mut max_edges = None;
    let mut include_synthetic = false;

    for pair in raw.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "investigation_id" => {
                if let Ok(id) = v.parse::<u64>() {
                    investigation_id = id;
                }
            }
            "max_nodes" => {
                if let Ok(n) = v.parse::<usize>() {
                    max_nodes = Some(n);
                }
            }
            "max_edges" => {
                if let Ok(n) = v.parse::<usize>() {
                    max_edges = Some(n);
                }
            }
            "include_synthetic" => {
                include_synthetic = v == "true" || v == "1";
            }
            _ => {}
        }
    }

    GraphQuery {
        investigation_id,
        max_nodes,
        max_edges,
        include_synthetic,
    }
}

pub fn handle_get_graph(
    store: &BTreeMap<u64, InvestigationRecord>,
    query: GraphQuery,
) -> Result<GraphResponse, GraphError> {
    let record = store
        .get(&query.investigation_id)
        .ok_or(GraphError::NotFound(query.investigation_id))?;

    if record.is_synthetic && !query.include_synthetic {
        return Err(GraphError::SyntheticExcluded(query.investigation_id));
    }

    let node_cap = clamp_limit(query.max_nodes, DEFAULT_MAX_NODES, HARD_MAX_NODES);
    let edge_cap = clamp_limit(query.max_edges, DEFAULT_MAX_EDGES, HARD_MAX_EDGES);

    let mut corroboration_sets: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for (_, src, dst, _, origin, host) in &record.raw_edges {
        let key = (origin.clone(), host.clone());
        corroboration_sets
            .entry(src.clone())
            .or_default()
            .insert(key.clone());
        corroboration_sets
            .entry(dst.clone())
            .or_default()
            .insert(key);
    }

    let total_nodes = record.raw_nodes.len();
    let nodes: Vec<GraphNode> = record
        .raw_nodes
        .iter()
        .take(node_cap)
        .map(|(id, kind, label, source_tool)| GraphNode {
            id: id.clone(),
            kind: kind.clone(),
            label: label.clone(),
            source_tool: source_tool.clone(),
            corroboration_count: corroboration_sets.get(id).map_or(0, BTreeSet::len),
        })
        .collect();

    let kept_ids: BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let total_edges = record.raw_edges.len();

    let edges: Vec<GraphEdge> = record
        .raw_edges
        .iter()
        .filter(|(_, src, dst, _, _, _)| {
            kept_ids.contains(src.as_str()) && kept_ids.contains(dst.as_str())
        })
        .take(edge_cap)
        .map(|(id, src, dst, rel, origin, host)| GraphEdge {
            id: id.clone(),
            source: src.clone(),
            target: dst.clone(),
            relation: rel.clone(),
            source_origin: origin.clone(),
            source_host: host.clone(),
        })
        .collect();

    let truncated = nodes.len() < total_nodes || edges.len() < total_edges;

    Ok(GraphResponse {
        investigation_id: record.id,
        is_synthetic: record.is_synthetic,
        truncated,
        nodes,
        edges,
    })
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn serialize_graph_json(graph: &GraphResponse) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        r#"{{"investigation_id":{},"is_synthetic":{},"truncated":{},"nodes":["#,
        graph.investigation_id, graph.is_synthetic, graph.truncated
    ));
    for (i, n) in graph.nodes.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            r#"{{"id":"{}","kind":"{}","label":"{}","source_tool":"{}","corroboration_count":{}}}"#,
            json_escape(&n.id),
            json_escape(&n.kind),
            json_escape(&n.label),
            json_escape(&n.source_tool),
            n.corroboration_count
        ));
    }
    out.push_str(r#"],"edges":["#);
    for (i, e) in graph.edges.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            r#"{{"id":"{}","source":"{}","target":"{}","relation":"{}","source_origin":"{}","source_host":"{}"}}"#,
            json_escape(&e.id),
            json_escape(&e.source),
            json_escape(&e.target),
            json_escape(&e.relation),
            json_escape(&e.source_origin),
            json_escape(&e.source_host)
        ));
    }
    out.push_str("]}");
    out
}

/// Builds `(status_code, content_type, body)` for `GET /api/graph`.
pub fn serve_graph_response(raw_query: &str) -> (u16, &'static str, String) {
    let store = default_store();
    let query = parse_graph_query(raw_query);
    match handle_get_graph(&store, query) {
        Ok(graph) => (
            200,
            "application/json; charset=utf-8",
            serialize_graph_json(&graph),
        ),
        Err(GraphError::NotFound(id)) => (
            404,
            "application/json; charset=utf-8",
            format!(r#"{{"error":"investigation_not_found","investigation_id":{id}}}"#),
        ),
        Err(GraphError::SyntheticExcluded(id)) => (
            403,
            "application/json; charset=utf-8",
            format!(r#"{{"error":"synthetic_fixture_requires_opt_in","investigation_id":{id}}}"#),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_requires_opt_in() {
        let (code, _, _) = serve_graph_response("investigation_id=1&include_synthetic=false");
        assert_eq!(code, 403);
    }

    #[test]
    fn fixture_returns_when_opted_in() {
        let (code, ct, body) =
            serve_graph_response("investigation_id=1&include_synthetic=true&max_nodes=2");
        assert_eq!(code, 200);
        assert_eq!(ct, "application/json; charset=utf-8");
        assert!(body.contains("\"truncated\":true"));
    }

    #[test]
    fn max_nodes_clamps_to_hard_cap() {
        let mut store = BTreeMap::new();
        let nodes = (0..400)
            .map(|i| {
                (
                    format!("ent:{i}"),
                    "node".to_string(),
                    format!("n-{i}"),
                    "huntsman-dingo".to_string(),
                )
            })
            .collect();
        store.insert(
            7,
            InvestigationRecord {
                id: 7,
                is_synthetic: false,
                raw_nodes: nodes,
                raw_edges: Vec::new(),
            },
        );
        let resp = handle_get_graph(
            &store,
            GraphQuery {
                investigation_id: 7,
                max_nodes: Some(99_999),
                max_edges: None,
                include_synthetic: false,
            },
        )
        .expect("should clamp");
        assert_eq!(resp.nodes.len(), HARD_MAX_NODES);
        assert!(resp.truncated);
    }
}
