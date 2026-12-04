use rusqlite::Connection;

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
    let actual = tables.iter().map(String::as_str).collect::<std::collections::BTreeSet<_>>();
    let documented = guide
        .lines()
        .filter_map(|line| line.strip_prefix("### `").and_then(|line| line.strip_suffix('`')))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        actual, documented,
        "document every current application table and remove obsolete table sections"
    );
}
