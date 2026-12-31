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

/// Weak components of this page only. Number by smallest member ID so
/// permutations of the same nodes and edges give the same group labels.
fn visible_components(graph: &GraphResponse) -> BTreeMap<&str, usize> {
    let mut links = BTreeMap::new();
    for node in &graph.nodes {
        links.insert(node.id.as_str(), Vec::new());
    }
    for edge in &graph.edges {
        let (a, b) = (edge.source.as_str(), edge.target.as_str());
        if links.contains_key(a) && links.contains_key(b) {
            if let Some(list) = links.get_mut(a) {
                list.push(b);
            }
            if let Some(list) = links.get_mut(b) {
                list.push(a);
            }
        }
    }
    let mut groups = BTreeMap::new();
    let mut pending = Vec::new();
    let mut group = 0;
    while let Some((root, neighbours)) = links.pop_first() {
        group += 1;
        groups.insert(root, group);
        pending.extend(neighbours);
        while let Some(id) = pending.pop() {
            if let Some(next) = links.remove(id) {
                groups.insert(id, group);
                pending.extend(next);
            }
        }
    }
    groups
}

pub fn serialize_graph_json(graph: &GraphResponse) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        r#"{{"investigation_id":{},"is_synthetic":{},"truncated":{},"nodes":["#,
        graph.investigation_id, graph.is_synthetic, graph.truncated
    ));
    let groups = visible_components(graph);
    // Count only returned edges so a truncated export can be replayed exactly.
    let mut degrees: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for edge in &graph.edges {
        degrees.entry(edge.source.as_str()).or_default().1 += 1;
        degrees.entry(edge.target.as_str()).or_default().0 += 1;
    }
    for (i, n) in graph.nodes.iter().enumerate() {
        let (incoming, outgoing) = degrees.get(n.id.as_str()).copied().unwrap_or_default();
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            r#"{{"id":"{}","kind":"{}","label":"{}","source_tool":"{}","corroboration_count":{},"visible_in":{incoming},"visible_out":{outgoing},"visible_group":{}}}"#,
            json_escape(&n.id),
            json_escape(&n.kind),
            json_escape(&n.label),
            json_escape(&n.source_tool),
            n.corroboration_count,
            groups[n.id.as_str()]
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

/// Builds a bounded graph from persisted incident observations only.
/// Provider labels represent source attribution, not independent corroboration.
pub fn persisted_incident_graph(
    db: &rusqlite::Connection,
    investigation_id: u64,
    max_nodes: Option<usize>,
    max_edges: Option<usize>,
) -> rusqlite::Result<Option<GraphResponse>> {
    let id = i64::try_from(investigation_id).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let exists: i64 = db.query_row(
        "SELECT COUNT(*) FROM investigations WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    if exists == 0 {
        return Ok(None);
    }
    let mut record = InvestigationRecord {
        id: investigation_id,
        is_synthetic: false,
        raw_nodes: Vec::new(),
        raw_edges: Vec::new(),
    };
    // An investigation may exist before incident ingestion.
    // Do not initialize or modify its schema during graph reads.
    let incident_table_exists: bool = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sqlite_master
            WHERE type='table' AND name='hd_incident_v1'
        )",
        [],
        |row| row.get(0),
    )?;

    if !incident_table_exists {
        return Ok(Some(GraphResponse {
            investigation_id,
            is_synthetic: false,
            truncated: false,
            nodes: Vec::new(),
            edges: Vec::new(),
        }));
    }

    let mut nodes = BTreeSet::new();
    let mut stmt = db.prepare(
        "SELECT seq,provider,incident,observation FROM hd_incident_v1
         WHERE investigation=?1 ORDER BY seq DESC LIMIT 257",
    )?;
    let mut rows = stmt.query_map([id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    // One extra row lets the client distinguish a complete graph from a window.
    for item in rows.by_ref().take(256) {
        let (seq, provider, incident, raw) = item?;
        let parsed: serde_json::Value =
            serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let incident_id = format!("incident:{provider}:{incident}");
        if nodes.insert(incident_id.clone()) {
            record.raw_nodes.push((
                incident_id.clone(),
                "incident".into(),
                incident,
                provider.clone(),
            ));
        }
        // Only organisation, service and report references from the
        // approved owned-scope schema are eligible. Account/domain IDs
        // and raw provider payloads must not enter the general graph.
        if let Some(scope) = parsed.get("scope") {
            for kind in ["organisation", "service", "report"] {
                let Some(value) = scope.get(kind).and_then(serde_json::Value::as_str) else {
                    continue;
                };
                if value.is_empty() || value == "unknown" {
                    continue;
                }
                let target = format!("{kind}:{value}");
                if nodes.insert(target.clone()) {
                    record.raw_nodes.push((
                        target.clone(),
                        kind.into(),
                        value.into(),
                        provider.clone(),
                    ));
                }
                record.raw_edges.push((
                    format!("incident-evidence:{seq}:{kind}"),
                    incident_id.clone(),
                    target,
                    "reported_for".into(),
                    provider.clone(),
                    provider.clone(),
                ));
            }
        }
    }
    let query = GraphQuery {
        investigation_id,
        max_nodes,
        max_edges,
        include_synthetic: false,
    };
    let more = rows.next().transpose()?.is_some();
    let mut graph = handle_get_graph(&BTreeMap::from([(investigation_id, record)]), query).ok();
    if let Some(graph) = &mut graph {
        graph.truncated |= more;
    }
    Ok(graph)
}

pub fn serve_persisted_graph_response(raw_query: &str) -> (u16, &'static str, String) {
    // Preserve the omitted-ID default, but never redirect a malformed ID to case 1.
    let mut seen = false;
    for pair in raw_query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key != "investigation_id" {
            continue;
        }
        if seen
            || !value.bytes().all(|byte| byte.is_ascii_digit())
            || !value.parse::<i64>().is_ok_and(|id| id > 0)
        {
            return (
                400,
                "application/json; charset=utf-8",
                r#"{"error":"invalid_investigation_id"}"#.into(),
            );
        }
        seen = true;
    }
    let query = parse_graph_query(raw_query);
    if query.include_synthetic {
        return serve_graph_response(raw_query);
    }
    let result = crate::investigations::with_db(false, |db| {
        persisted_incident_graph(db, query.investigation_id, query.max_nodes, query.max_edges)
    });
    match result {
        Ok(Some(graph)) => (
            200,
            "application/json; charset=utf-8",
            serialize_graph_json(&graph),
        ),
        Ok(None) => (
            404,
            "application/json; charset=utf-8",
            format!(
                r#"{{"error":"investigation_not_found","investigation_id":{}}}"#,
                query.investigation_id
            ),
        ),
        Err(_) => (
            503,
            "application/json; charset=utf-8",
            r#"{"error":"incident_graph_unavailable"}"#.into(),
        ),
    }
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
    #[test]
    fn existing_investigation_without_incident_table_returns_empty_graph() -> rusqlite::Result<()> {
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1);",
        )?;

        let graph =
            persisted_incident_graph(&db, 1, None, None)?.ok_or(rusqlite::Error::InvalidQuery)?;

        assert_eq!(graph.investigation_id, 1);
        assert!(!graph.is_synthetic);
        assert!(graph.nodes.is_empty());
        assert!(graph.edges.is_empty());

        assert!(persisted_incident_graph(&db, 2, None, None)?.is_none());
        Ok(())
    }

    #[test]
    fn graph_marks_omitted_observations_even_when_nodes_repeat() -> rusqlite::Result<()> {
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1),(2);
             CREATE TABLE hd_incident_v1(
                 seq INTEGER PRIMARY KEY, investigation INTEGER,
                 provider TEXT, incident TEXT, observation TEXT
             );
             INSERT INTO hd_incident_v1 VALUES(1,2,'example','other','{}');
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<256)
             INSERT INTO hd_incident_v1(investigation,provider,incident,observation)
             SELECT 1,'example','repeat','{}' FROM n;",
        )?;
        let read =
            || persisted_incident_graph(&db, 1, None, None)?.ok_or(rusqlite::Error::InvalidQuery);
        assert!(!read()?.truncated);
        db.execute(
            "INSERT INTO hd_incident_v1 VALUES(0,1,'example','older','{}')",
            [],
        )?;
        let graph = read()?;
        assert!(graph.truncated);
        assert_eq!(graph.nodes.len(), 1);
        assert_eq!(graph.nodes[0].label, "repeat");
        Ok(())
    }

    #[test]
    fn persisted_graph_excludes_private_scope_and_is_investigation_scoped() -> rusqlite::Result<()>
    {
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE investigations(id INTEGER PRIMARY KEY);
             INSERT INTO investigations VALUES(1),(2);
             CREATE TABLE hd_incident_v1(
                 seq INTEGER PRIMARY KEY,
                 investigation INTEGER NOT NULL,
                 provider TEXT NOT NULL,
                 incident TEXT NOT NULL,
                 observation TEXT NOT NULL
             );",
        )?;
        let record = serde_json::json!({
            "incident": "I1",
            "scope": {
                "organisation": "ExampleOrg",
                "service": "ExampleService",
                "report": "R1",
                "account": "private-account",
                "domain": "private-domain"
            }
        });
        db.execute(
            "INSERT INTO hd_incident_v1(investigation,provider,incident,observation)
             VALUES(1,'owned-v1','I1',?1)",
            [record.to_string()],
        )?;
        let graph =
            persisted_incident_graph(&db, 1, None, None)?.ok_or(rusqlite::Error::InvalidQuery)?;
        assert!(!graph.is_synthetic);
        assert_eq!(graph.nodes.len(), 4);
        assert_eq!(graph.edges.len(), 3);
        let serialized = serialize_graph_json(&graph);
        let view: serde_json::Value = serde_json::from_str(&serialized).expect("graph JSON");
        assert_eq!(view["nodes"][0]["visible_out"], 3);
        assert_eq!(view["nodes"][1]["visible_in"], 1);
        let mut limited = graph.clone();
        limited.edges.truncate(1);
        limited.truncated = true;
        let json = serialize_graph_json(&limited);
        let page: serde_json::Value = serde_json::from_str(&json).expect("limited graph JSON");
        assert_eq!(page["nodes"][0]["visible_out"], 1);
        assert_eq!(page["nodes"][2]["visible_in"], 0);
        assert_eq!(json, serialize_graph_json(&limited));
        let group = |index: usize| &page["nodes"][index]["visible_group"];
        assert_eq!(group(0), group(1));
        assert_ne!(group(0), group(2));
        assert_ne!(group(2), group(3));
        let mut shuffled = graph.clone();
        shuffled.nodes.reverse();
        shuffled.edges.reverse();
        assert_eq!(visible_components(&graph), visible_components(&shuffled));
        assert!(visible_components(&graph).values().all(|&id| id == 1));
        assert!(!serialized.contains("private-account"));
        assert!(!serialized.contains("private-domain"));
        let other =
            persisted_incident_graph(&db, 2, None, None)?.ok_or(rusqlite::Error::InvalidQuery)?;
        assert!(other.nodes.is_empty());
        assert!(persisted_incident_graph(&db, 3, None, None)?.is_none());
        Ok(())
    }
}
