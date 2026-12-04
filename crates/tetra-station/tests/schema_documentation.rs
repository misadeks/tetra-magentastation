use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn full_schema_reference_matches_the_database() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("SQLITE_SCHEMA.md");
    let guide = std::fs::read_to_string(path)
        .expect("docs/SQLITE_SCHEMA.md must document the complete current schema")
        .replace("\r\n", "\n");
    let schema = include_str!("../src/schema.sql").replace("\r\n", "\n");
    let block = guide
        .split_once("<!-- sqlite-schema:start -->")
        .and_then(|(_, rest)| rest.split_once("<!-- sqlite-schema:end -->"))
        .map(|(block, _)| block.trim())
        .expect("the schema reference must contain its marked SQL block");
    let documented = block
        .strip_prefix("```sql\n")
        .and_then(|block| block.strip_suffix("```"))
        .expect("the marked schema must be a complete SQL code block")
        .trim();
    assert!(
        documented == schema.trim(),
        "update docs/SQLITE_SCHEMA.md with the current schema.sql"
    );

    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    connection.execute_batch(&schema).unwrap();
    for block in guide.split("```sql\n").skip(1) {
        let (sql, _) = block.split_once("```").expect("SQL code blocks must be closed");
        if sql.trim_start().starts_with("SELECT ") {
            connection
                .prepare(sql)
                .unwrap_or_else(|error| panic!("documented inspection query is invalid: {error}"));
        }
    }
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap();
    let tables = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(!tables.is_empty());
    let actual = tables.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let documented = guide
        .lines()
        .filter_map(|line| line.strip_prefix("### `").and_then(|line| line.strip_suffix('`')))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        actual, documented,
        "document every current application table and remove obsolete table sections"
    );
}

#[test]
fn relationship_graph_matches_tables_columns_and_foreign_keys() {
    let graph = include_str!("../../../docs/SQLITE_SCHEMA_GRAPH.md");
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch(include_str!("../src/schema.sql")).unwrap();
    let tables = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<BTreeSet<_>, _>>()
        .unwrap();
    let mut columns = BTreeMap::new();
    let mut actual_edges = BTreeSet::new();
    for table in &tables {
        let fields = connection
            .prepare("SELECT name,type FROM pragma_table_info(?)")
            .unwrap()
            .query_map([table], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .unwrap()
            .collect::<Result<BTreeMap<_, _>, _>>()
            .unwrap();
        columns.insert(table.clone(), fields);
        let mut keys: BTreeMap<(i64, String), Vec<(String, String)>> = BTreeMap::new();
        let mut statement = connection
            .prepare(r#"SELECT id,"table","from","to" FROM pragma_foreign_key_list(?) ORDER BY id,seq"#)
            .unwrap();
        let entries = statement
            .query_map([table], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .unwrap();
        for entry in entries {
            let (id, parent, from, to) = entry.unwrap();
            keys.entry((id, parent)).or_default().push((from, to));
        }
        for ((_, parent), fields) in keys {
            let from = fields.iter().map(|(from, _)| from.as_str()).collect::<Vec<_>>().join(",");
            let to = fields.iter().map(|(_, to)| to.as_str()).collect::<Vec<_>>().join(",");
            actual_edges.insert(format!(r#"{table} -->|"{from} -> {to}"| {parent}"#));
        }
    }

    let mut shown_tables = BTreeSet::new();
    let mut shown_edges = BTreeSet::new();
    for line in graph.lines().map(str::trim) {
        if let Some((table, label)) = line.split_once("[\"") {
            let mut fields = label
                .strip_suffix("\"]")
                .expect("graph nodes must have closed labels")
                .split("<br/>");
            assert_eq!(fields.next(), Some(table));
            let actual = columns.get(table).expect("graph table must exist");
            for field in fields {
                let (name, kind) = field.split_once(" : ").expect("graph fields need their SQLite types");
                assert_eq!(
                    actual.get(name).map(String::as_str),
                    Some(kind),
                    "graph field {table}.{name} must match its actual SQLite column"
                );
            }
            shown_tables.insert(table.to_owned());
        } else if line.contains(" -->|") {
            shown_edges.insert(line.to_owned());
        }
    }
    assert_eq!(tables, shown_tables, "the relationship graphs must show every application table");
    assert_eq!(
        actual_edges, shown_edges,
        "the relationship graphs must match every declared foreign key"
    );
}
