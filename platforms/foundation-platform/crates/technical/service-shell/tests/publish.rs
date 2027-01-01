//! What goes outside: two documents, made of the services' own.

use std::{collections::BTreeMap, path::Path};

use serde_json::{json, Value};
use service_shell::publish::{joined, services_in, Reader};

/// The services' documents, from the package directory a test runs in. Regenerate with
/// `cargo run -p service-shell --bin join-openapi -- generated/openapi` from the platform root.
const DOCUMENTS: &str = "../../../generated/openapi";

#[test]
fn the_committed_documents_are_what_the_services_say() -> anyhow::Result<()> {
    let folder = Path::new(DOCUMENTS);
    let services = services_in(folder)?;
    for reader in Reader::ALL {
        let committed = std::fs::read_to_string(folder.join(reader.file())).unwrap_or_default();
        let committed: Value = serde_json::from_str(&committed).unwrap_or_default();
        assert!(
            committed == joined(&services, reader)?,
            "{} is not the services' documents joined",
            reader.file()
        );
    }
    Ok(())
}

/// A document of one `operation` at `GET path`, with these `schemas`.
fn service(path: &str, security: &Value, schemas: &Value) -> Value {
    let answer = json!({ "$ref": "#/components/schemas/Thing" });
    let content = json!({ "application/json": { "schema": answer } });
    let mut document = json!({
        "openapi": "3.1.0",
        "info": { "title": "one", "version": "1" },
        "servers": [{ "url": format!("https://{}.example.test", path.trim_matches('/')) }],
        "paths": { path: { "get": {
            "operationId": "things",
            "responses": { "200": { "description": "things", "content": content } },
        } } },
        "components": {
            "schemas": schemas,
            "securitySchemes": {
                "memberToken": { "type": "http", "scheme": "bearer" },
                "staffToken": { "type": "http", "scheme": "bearer" },
                "serviceSecret": { "type": "http", "scheme": "bearer" },
            },
        },
    });
    if !security.is_null() {
        document["paths"][path]["get"]["security"] = security.clone();
    }
    document
}

fn both(one: Value, other: Value) -> BTreeMap<String, Value> {
    BTreeMap::from([("one".to_owned(), one), ("other".to_owned(), other)])
}

fn thing(says: &str) -> Value {
    json!({
        "Thing": { "type": "object", "properties": { "part": { "$ref": "#/components/schemas/Part" } } },
        "Part": { "type": "string", "description": says },
        "Unnamed": { "type": "string", "description": says },
    })
}

#[test]
fn an_operation_is_in_the_document_of_whom_its_door_lets_in() -> anyhow::Result<()> {
    for (security, customers, staff) in [
        (json!([{}]), true, false),
        (json!([{ "memberToken": [] }]), true, false),
        (json!([{}, { "memberToken": [] }]), true, false),
        (json!([{ "staffToken": ["Admin"] }]), false, true),
        (json!([{ "serviceSecret": ["web"] }]), false, false),
    ] {
        let services = BTreeMap::from([("one".to_owned(), service("/a", &security, &thing("a")))]);
        for (reader, there) in [(Reader::Customers, customers), (Reader::Staff, staff)] {
            let document = joined(&services, reader)?;
            let item = &document["paths"]["/a"];
            assert_eq!(item.is_object(), there, "{security} {reader:?}");
            let schemas = &document["components"]["schemas"];
            assert_eq!(schemas["Part"].is_object(), there, "{security} {reader:?}");
            assert!(schemas["Unnamed"].is_null());
            if there {
                assert_eq!(item["get"]["security"], security);
                assert_eq!(item["servers"][0]["url"], "https://a.example.test");
            }
        }
    }
    for wrong in [
        Value::Null,
        json!([{ "someoneElse": [] }]),
        json!([{ "memberToken": [] }, { "staffToken": [] }]),
    ] {
        let services = BTreeMap::from([("one".to_owned(), service("/a", &wrong, &thing("a")))]);
        assert!(joined(&services, Reader::Customers).is_err(), "{wrong}");
    }
    Ok(())
}

#[test]
fn one_name_has_one_meaning_and_one_address_one_service() -> anyhow::Result<()> {
    let anyone = json!([{}]);
    let one = || service("/a", &anyone, &thing("a"));
    let same = both(one(), service("/b", &anyone, &thing("a")));
    let document = joined(&same, Reader::Customers)?;
    assert!(document["paths"]["/a"].is_object() && document["paths"]["/b"].is_object());

    let differs = both(one(), service("/b", &anyone, &thing("b")));
    assert!(joined(&differs, Reader::Customers).is_err());
    assert!(joined(&both(one(), one()), Reader::Customers).is_err());

    // Those of the other document are not in this one's way.
    let staff = json!([{ "staffToken": [] }]);
    let apart = both(one(), service("/b", &staff, &thing("b")));
    assert!(joined(&apart, Reader::Customers).is_ok());
    Ok(())
}
